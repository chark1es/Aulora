//! Workspace settings, members, roles, channels, invitations and the audit log.
//!
//! The `workspace` stream carries what every member shares, `user:<id>` what is
//! personal. Lists that can grow without limit are queries with a cursor.
use crate::{Command, Id, Query};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::{collections::BTreeSet, fmt};

/// The role that every person holds. 1.x called it `@everyone`.
pub const EVERYONE: &str = "everyone";
/// People in a group conversation, with the one who starts it.
pub const MAX_GROUP: usize = 10;

macro_rules! permissions {
    ($($(#[$note:meta])* $name:ident = $bit:literal,)*) => {
        /// The numbers are bit positions. They are the same as in 1.x and in every
        /// imported mask, so never move or reuse one.
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(rename_all = "camelCase")]
        #[repr(u8)]
        pub enum Permission {
            $($(#[$note])* $name = $bit,)*
        }
        impl Permission {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];
        }
    };
}

permissions! {
    ViewChannel = 0,
    ManageChannels = 1,
    ManageRoles = 2,
    ManageWorkspace = 3,
    ViewAuditLog = 4,
    CreateInvites = 5,
    /// Retired. The bit stays reserved.
    ManageEmoji = 6,
    Kick = 7,
    Ban = 8,
    Timeout = 9,
    ChangeOwnNickname = 10,
    ManageNicknames = 11,
    SendMessages = 12,
    SendInThreads = 13,
    CreateThreads = 14,
    AttachFiles = 15,
    /// Retired. The bit stays reserved.
    EmbedLinks = 16,
    AddReactions = 17,
    MentionEveryone = 18,
    ManageMessages = 19,
    PinMessages = 20,
    ReadHistory = 21,
    Administrator = 22,
    Connect = 23,
    Speak = 24,
    Stream = 25,
    UseVideo = 26,
    /// Only ends calls, as in 1.x. Muting someone needs `ModerateAudio`.
    MuteMembers = 27,
    /// Retired. The bit stays reserved.
    DeafenMembers = 28,
    /// Retired. Imported holders can still end calls.
    MoveMembers = 29,
    ViewKanban = 30,
    EditKanban = 31,
    CommentKanban = 32,
    ManageKanban = 33,
    ViewNotes = 34,
    CreateNotes = 35,
    EditNotes = 36,
    DeleteNotes = 37,
    ManageNotes = 38,
    DeleteInvites = 39,
    ManageBots = 40,
    ManageWebhooks = 41,
    StartTranscription = 42,
    ViewTranscripts = 43,
    ManageTranscription = 44,
    CreateGuestLinks = 45,
    ManageGuestAccess = 46,
    ScheduleCalls = 47,
    ManageScheduledCalls = 48,
    ViewScheduledCalls = 49,
    /// Mutes someone in a call. New in 2.0. Nobody has it until a role grants
    /// it, not even an owner or an administrator.
    ModerateAudio = 50,
}

/// A set of permissions. In JSON it is a decimal string, because JavaScript
/// can't hold 64 bits in a number.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Permissions(u64);

impl Permissions {
    pub const NONE: Self = Self(0);
    /// What owners and administrators hold: every permission of 1.x.
    pub const ALL: Self = Self((1 << 50) - 1);
    /// These count only when a role or an override grants them by name.
    pub const EXPLICIT: Self = Self::of(&[Permission::ModerateAudio]);
    /// Kept in stored masks, and never granted again.
    pub const RETIRED: Self = Self::of(&[
        Permission::ManageEmoji,
        Permission::EmbedLinks,
        Permission::DeafenMembers,
        Permission::MoveMembers,
    ]);
    pub const KNOWN: Self = Self::ALL.with(Self::EXPLICIT);

    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }
    pub const fn bits(self) -> u64 {
        self.0
    }
    pub const fn of(list: &[Permission]) -> Self {
        let mut bits = 0;
        let mut i = 0;
        while i < list.len() {
            bits |= 1 << (list[i] as u8);
            i += 1;
        }
        Self(bits)
    }
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
    pub const fn both(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    /// Whether the bit itself is set. To decide something, ask [`has`](Self::has).
    pub const fn contains(self, permission: Permission) -> bool {
        self.0 & (1 << (permission as u8)) != 0
    }
    /// Whether this set allows it. `Administrator` stands for everything
    /// except the explicit grants.
    pub const fn has(self, permission: Permission) -> bool {
        self.contains(permission)
            || (self.contains(Permission::Administrator) && !Self::EXPLICIT.contains(permission))
    }
    /// Ending someone else's call, by the rule of 1.x.
    pub const fn ends_calls(self) -> bool {
        self.has(Permission::MuteMembers) || self.has(Permission::MoveMembers)
    }
}

impl fmt::Debug for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Permissions({:#x})", self.0)
    }
}
impl Serialize for Permissions {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for Permissions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        // `parse` alone would also take a plus sign.
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(D::Error::custom("not a permission mask"));
        }
        text.parse()
            .map(Self)
            .map_err(|_| D::Error::custom("not a permission mask"))
    }
}

/// Where a permission is asked for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "camelCase")]
pub enum Scope {
    Workspace,
    Category(Id),
    Channel(Id),
}

/// Whom an override is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "camelCase")]
pub enum Target {
    Role(Id),
    Member(Id),
}

/// What is in neither set is inherited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Override {
    pub target: Target,
    pub allow: Permissions,
    pub deny: Permissions,
}

/// Optional parts of the product. An operator's switch, apart from any role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Addon {
    Kanban,
    Notes,
    ScheduledCalls,
    GuestCalls,
    Transcription,
    Github,
    Calendar,
    Drive,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub signup_enabled: bool,
    pub invite_only: bool,
    /// Who may create an account. Empty admits every address.
    pub allowed_email_domains: Vec<String>,
    pub voice_enabled: bool,
    pub video_enabled: bool,
    pub screen_share_enabled: bool,
    /// See [`Workspace::pip_video_enabled`].
    pub pip_video_enabled: bool,
    /// See [`Workspace::video_reduction_enabled`].
    pub video_reduction_enabled: bool,
    pub max_call_participants: u32,
    /// How long the audit log is kept. Zero keeps it forever. `None` means that
    /// nobody has decided yet, as after an import, and nothing is deleted.
    pub audit_days: Option<u32>,
    /// The ones that are on.
    pub addons: BTreeSet<Addon>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            signup_enabled: true,
            invite_only: true,
            allowed_email_domains: Vec::new(),
            voice_enabled: true,
            video_enabled: true,
            screen_share_enabled: true,
            pip_video_enabled: true,
            video_reduction_enabled: true,
            max_call_participants: 10,
            audit_days: None,
            addons: BTreeSet::new(),
        }
    }
}

fn on() -> bool {
    true
}

/// What every member may know about the workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: Id,
    pub name: String,
    pub description: String,
    pub icon_seed: String,
    pub logo: Option<Id>,
    pub owners: Vec<Id>,
    pub invite_only: bool,
    pub voice_enabled: bool,
    pub video_enabled: bool,
    pub screen_share_enabled: bool,
    /// Whether an app may show pictures of a call outside its own window. This and the next
    /// one are for emergencies: they turn a part off that has a fault, in every app, without
    /// a new version. Every app that has the part has to follow them, also during a call.
    #[serde(default = "on")]
    pub pip_video_enabled: bool,
    /// Whether an app may lower or turn off someone's camera by itself, because their
    /// connection is poor.
    #[serde(default = "on")]
    pub video_reduction_enabled: bool,
    pub max_call_participants: u32,
    pub addons: BTreeSet<Addon>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Role {
    pub id: Id,
    pub name: String,
    pub color: Option<String>,
    /// Higher outranks lower. [`EVERYONE`] is always 0.
    pub position: i32,
    pub permissions: Permissions,
    pub hoisted: bool,
    pub mentionable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: Id,
    pub name: String,
    pub position: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Text,
    Announcement,
    Voice,
    Dm,
    GroupDm,
}

impl ChannelKind {
    pub const fn is_direct(self) -> bool {
        matches!(self, Self::Dm | Self::GroupDm)
    }
}

/// A channel as one member sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: Id,
    pub kind: ChannelKind,
    pub category: Option<Id>,
    pub name: Option<String>,
    pub topic: Option<String>,
    pub position: i32,
    pub private: bool,
    pub archived: bool,
    /// Whether the viewer has joined it.
    pub joined: bool,
    /// The viewer's rights here.
    pub permissions: Permissions,
    /// Everyone in a conversation. Empty for other channels, which
    /// [`ChannelMembers`] pages.
    pub people: Vec<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    Chat,
    Meetings,
    Board,
    Notes,
    Github,
    Calendar,
    Drive,
}

/// Tells "the operator turned this off" apart from "your roles don't allow it".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionState {
    Available,
    Disabled,
    NoAccess,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    pub user: Id,
    pub owner: bool,
    pub nickname: Option<String>,
    /// Without [`EVERYONE`].
    pub roles: Vec<Id>,
    pub timeout_until: Option<i64>,
    /// In the workspace, before any override.
    pub permissions: Permissions,
    pub sections: Vec<(Section, SectionState)>,
}

/// Replaces everything the client held about its own rights and its channels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Access {
    /// `None` for an account that isn't a member.
    pub me: Option<Me>,
    /// Without conversations. If `more`, continue with [`Channels`].
    pub channels: Vec<Channel>,
    pub more: bool,
}

/// The snapshot of `workspace`. Its events replace one part each:
/// `workspace`, `roles`, `categories`, `access`, `channel` ([`Channel`]) and
/// `member` ([`MemberChange`]). `invite` ([`InviteChange`]) belongs to the list of
/// [`Invites`] and has no data for whoever may not see that.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub workspace: Workspace,
    pub roles: Vec<Role>,
    pub categories: Vec<Category>,
    pub access: Access,
}

/// The snapshot of `user:<id>`. Its events are `access`, `direct` ([`Channel`])
/// and `preference` ([`Preference`]). `own` has all of this again, because which
/// conversations there are has changed: after joining, and after leaving one. It
/// replaces what the client holds, as a snapshot does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSnapshot {
    pub member: bool,
    /// The pinned ones and the newest others. If `more`, continue with [`Directs`].
    pub directs: Vec<Channel>,
    pub more: bool,
    /// By channel ID. If `more_preferences`, continue with [`Preferences`].
    pub preferences: Vec<Preference>,
    #[serde(default)]
    pub more_preferences: bool,
}

/// One person's own arrangement of a channel. Nobody else sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preference {
    pub channel: Id,
    pub pinned_at: Option<i64>,
    pub hidden: bool,
}

/// A part of how one person arranges their channels, by channel ID. If `more`,
/// continue with [`Preferences`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Arrangement {
    pub preferences: Vec<Preference>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub user: Id,
    pub owner: bool,
    pub bot: bool,
    pub nickname: Option<String>,
    pub roles: Vec<Id>,
    pub joined_at: i64,
    pub timeout_until: Option<i64>,
}

/// `member` is `None` once the person has left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberChange {
    pub user: Id,
    pub member: Option<MemberView>,
}

/// `invite` is `None` once it is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteChange {
    pub id: Id,
    pub invite: Option<Invite>,
}

/// What decided about a permission, last word first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Source {
    /// No role grants it.
    Nobody,
    NotMember,
    Owner,
    Administrator {
        role: Id,
    },
    /// The bot's own grants or its list of channels.
    Bot,
    Role {
        role: Id,
    },
    Override {
        scope: Scope,
        target: Target,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub permission: Permission,
    pub allowed: bool,
    pub by: Source,
}

/// Someone's rights, and why. A ban or a timeout is reported beside the rights
/// that the roles would give.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    pub user: Id,
    pub member: bool,
    pub owner: bool,
    pub banned: bool,
    pub timeout_until: Option<i64>,
    /// Always true outside a channel, for a member.
    pub visible: bool,
    pub permissions: Permissions,
    pub decisions: Vec<Decision>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ban {
    pub user: Id,
    pub actor: Option<Id>,
    pub reason: Option<String>,
    pub at: i64,
    /// `None` is permanent.
    pub expires_at: Option<i64>,
    /// They have deleted their account since. The ban still keeps them out, and nothing
    /// says who it was.
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: String,
    /// `None` for the server itself.
    pub actor: Option<Id>,
    pub action: String,
    pub target: Option<String>,
    pub metadata: serde_json::Value,
    pub at: i64,
}

/// The last row of a page, to ask for the next one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub at: i64,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<Cursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InviteKind {
    Link,
    /// For one address, once.
    Email,
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InviteStatus {
    Active,
    Revoked,
    Expired,
    Exhausted,
}

/// What became of the mail with an invite. A `reason` is a sentence for people.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum InviteMail {
    /// It waits for its turn. With a reason, a try has failed and there will be
    /// another.
    Waiting { reason: Option<String> },
    /// The mail relay has taken it. Whether it arrived, the server can't know.
    Sent,
    /// Nobody tries again. The link works for as long as the invite does, and a new invite sends a
    /// new mail.
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Redemption {
    pub user: Id,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub id: Id,
    pub kind: InviteKind,
    pub status: InviteStatus,
    pub created_by: Id,
    pub created_at: i64,
    pub note: Option<String>,
    /// The last characters of the code, to tell invites apart.
    pub hint: String,
    pub email: Option<String>,
    /// `None` if the server sent no mail for it, also because it was over before that.
    pub mail: Option<InviteMail>,
    /// Zero is unlimited.
    pub max_uses: i32,
    pub uses: i32,
    pub expires_at: Option<i64>,
    /// The ten latest.
    pub redemptions: Vec<Redemption>,
}

/// What an account may know about an invite before it joins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvitePreview {
    pub workspace: String,
    /// `None` if there is no such invite.
    pub status: Option<InviteStatus>,
    pub expires_at: Option<i64>,
    /// `j***@example.com`, if the invite is for one address.
    pub restricted_to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowedAddress {
    pub id: Id,
    /// `sam@example.com`, or `@example.com` for a whole domain.
    pub pattern: String,
    pub note: Option<String>,
    pub added_by: Id,
    pub added_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Joining {
    pub workspace: String,
    pub member: bool,
    pub invite_only: bool,
    pub banned: bool,
    pub allowlisted: bool,
    pub email_verified: bool,
    pub email_hint: Option<String>,
}

/// The canonical form of anything that a person pastes or types as an invite:
/// a whole link or a bare code, in any case, with or without dashes. The
/// stored hash is taken over this form, exactly as in 1.x.
pub fn normalize_code(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let code = match lower.find("/invite/") {
        Some(at) => input[at + 8..]
            .split(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .next()
            .filter(|code| !code.is_empty())
            .unwrap_or(input),
        None => input,
    };
    let code: String = code
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .collect();
    if code.len() == 48 && code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return code.to_ascii_lowercase();
    }
    code.to_uppercase()
        .chars()
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect()
}

/// `/?channel=<id>` at the workspace's address, as 1.x copied it.
pub fn channel_link(origin: &str, channel: &Id) -> String {
    format!("{}/?channel={channel}", origin.trim_end_matches('/'))
}

/// The workspace's address and the channel in a copied link. A client picks the
/// matching profile, then asks [`GetChannel`], which also checks access.
pub fn parse_channel_link(link: &str) -> Option<(&str, Id)> {
    let (address, query) = link.trim().split_once('?')?;
    let origin = address.trim_end_matches('/');
    let host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    if host.is_empty() || host.contains(['/', '@', '#', '\\']) {
        return None;
    }
    let query = query.split('#').next()?;
    let id = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("channel="))?;
    Some((origin, Id::new(id)?))
}

macro_rules! requests {
    ($kind:ident: $($(#[$note:meta])* $name:ident($wire:literal $(, LARGE = $large:literal)?) -> $output:ty {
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
            $(const LARGE: bool = $large;)?
            type Output = $output;
        }
    )*};
}

requests! { Command:
    /// Fields left out stay as they are.
    ///
    /// Here and in every command below, a field that begins with `before` is what the person saw
    /// when they made this change. If somebody else has made something else of it since, it is a
    /// [`Conflict`](crate::Code::Conflict), and nothing is changed. Without it nobody compares.
    UpdateWorkspace("access.update_workspace") -> () {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        before_name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        before_description: Option<String>,
        #[serde(default)]
        icon_seed: Option<String>,
    }
    /// Fields left out stay as they are. Only an owner changes `audit_days`.
    UpdateSettings("access.update_settings") -> () {
        #[serde(default)]
        signup_enabled: Option<bool>,
        #[serde(default)]
        invite_only: Option<bool>,
        #[serde(default)]
        allowed_email_domains: Option<Vec<String>>,
        #[serde(default)]
        before_email_domains: Option<Vec<String>>,
        #[serde(default)]
        voice_enabled: Option<bool>,
        #[serde(default)]
        video_enabled: Option<bool>,
        #[serde(default)]
        screen_share_enabled: Option<bool>,
        #[serde(default)]
        pip_video_enabled: Option<bool>,
        #[serde(default)]
        video_reduction_enabled: Option<bool>,
        #[serde(default)]
        max_call_participants: Option<u32>,
        #[serde(default)]
        audit_days: Option<u32>,
    }
    SetAddon("access.set_addon") -> () {
        addon: Addon,
        enabled: bool,
    }
    /// Needs a sign-in that was confirmed a moment ago.
    Promote("access.promote") -> () {
        user: Id,
    }
    /// Needs a sign-in that was confirmed a moment ago. Owners are peers, and
    /// the last one stays.
    Demote("access.demote") -> () {
        user: Id,
    }

    CreateRole("access.create_role") -> Id {
        name: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        permissions: Permissions,
        #[serde(default)]
        hoisted: bool,
        #[serde(default)]
        mentionable: bool,
        /// By default as high as the caller may place it.
        #[serde(default)]
        position: Option<i32>,
    }
    /// Fields left out stay as they are. An empty color removes it.
    UpdateRole("access.update_role") -> () {
        role: Id,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        before_name: Option<String>,
        #[serde(default)]
        color: Option<String>,
        /// Empty if it had none.
        #[serde(default)]
        before_color: Option<String>,
        #[serde(default)]
        hoisted: Option<bool>,
        #[serde(default)]
        mentionable: Option<bool>,
    }
    /// Replaces all of them, so an old set would give back what somebody has just taken away.
    /// Clients always send `before`.
    SetRolePermissions("access.set_role_permissions") -> () {
        role: Id,
        permissions: Permissions,
        #[serde(default)]
        before: Option<Permissions>,
    }
    /// Every role below the caller's highest, highest first. `before` is their order when somebody
    /// changed it. Clients always send it: an old order would undo what somebody else has just
    /// done, and with it who stands above whom.
    ArrangeRoles("access.arrange_roles") -> () {
        roles: Vec<Id>,
        #[serde(default)]
        before: Option<Vec<Id>>,
    }
    DeleteRole("access.delete_role") -> () {
        role: Id,
    }
    AssignRole("access.assign_role") -> () {
        user: Id,
        role: Id,
    }
    UnassignRole("access.unassign_role") -> () {
        user: Id,
        role: Id,
    }

    /// Without a nickname, the account's own name shows again.
    SetNickname("access.set_nickname") -> () {
        user: Id,
        nickname: Option<String>,
        /// Empty if there was none.
        #[serde(default)]
        before: Option<String>,
    }
    /// Someone in a timeout can read and do nothing else. Without a duration
    /// the timeout ends.
    TimeOut("access.time_out") -> () {
        user: Id,
        duration_ms: Option<i64>,
    }
    Kick("access.kick") -> () {
        user: Id,
    }
    /// Without a duration it is permanent. Banning someone again replaces the terms.
    BanUser("access.ban") -> () {
        user: Id,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        duration_ms: Option<i64>,
    }
    Unban("access.unban") -> () {
        user: Id,
    }

    CreateCategory("access.create_category") -> Id {
        name: String,
    }
    RenameCategory("access.rename_category") -> () {
        category: Id,
        name: String,
        #[serde(default)]
        before: Option<String>,
    }
    /// The named categories change places among themselves, first to last.
    ArrangeCategories("access.arrange_categories") -> () {
        categories: Vec<Id>,
    }
    /// Its channels stay, without a category.
    DeleteCategory("access.delete_category") -> () {
        category: Id,
    }
    /// Replaces every override of a category or a channel.
    SetOverrides("access.set_overrides") -> () {
        scope: Scope,
        overrides: Vec<Override>,
        /// All that there were. Clients always send it: an old list would give back what somebody
        /// has just taken away.
        #[serde(default)]
        before: Option<Vec<Override>>,
    }
    ClearOverride("access.clear_override") -> () {
        scope: Scope,
        target: Target,
    }

    /// Whoever makes a channel is in it.
    CreateChannel("access.create_channel") -> Id {
        kind: ChannelKind,
        name: String,
        #[serde(default)]
        topic: Option<String>,
        #[serde(default)]
        category: Option<Id>,
        #[serde(default)]
        private: bool,
        /// Let into a private channel, together with the caller.
        #[serde(default)]
        members: Vec<Id>,
        /// Everyone who holds one of these now is let into a private channel.
        #[serde(default)]
        roles: Vec<Id>,
        #[serde(default)]
        overrides: Vec<Override>,
    }
    /// Fields left out stay as they are. An empty topic removes it.
    UpdateChannel("access.update_channel") -> () {
        channel: Id,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        before_name: Option<String>,
        #[serde(default)]
        topic: Option<String>,
        /// Empty if there was none.
        #[serde(default)]
        before_topic: Option<String>,
    }
    ArchiveChannel("access.archive_channel") -> () {
        channel: Id,
        archived: bool,
    }
    /// The named channels change places among themselves inside one category.
    ArrangeChannels("access.arrange_channels") -> () {
        channels: Vec<Id>,
    }
    /// Moves a channel to a category, or out of all of them, in front of
    /// another channel or to the end. For keyboards and touch as for dragging.
    MoveChannel("access.move_channel") -> () {
        channel: Id,
        category: Option<Id>,
        #[serde(default)]
        before: Option<Id>,
    }
    /// Nobody falls out of a channel by this. One that becomes private keeps those whom
    /// [`Staying`] names, and `members` come in as well. Show them before. One that becomes
    /// public keeps everybody who is in it, and everyone whose roles allow it can read all of it.
    SetPrivate("access.set_private") -> () {
        channel: Id,
        private: bool,
        #[serde(default)]
        members: Vec<Id>,
    }
    AddChannelMember("access.add_channel_member") -> () {
        channel: Id,
        user: Id,
    }
    RemoveChannelMember("access.remove_channel_member") -> () {
        channel: Id,
        user: Id,
    }
    JoinChannel("access.join_channel") -> () {
        channel: Id,
    }
    LeaveChannel("access.leave_channel") -> () {
        channel: Id,
    }
    /// Keeps these people out of the channel, whatever their roles allow, and lets the others in
    /// again. It says only what changes: with a whole list, two managers at once would let somebody
    /// in again whom the other one has just kept out.
    BlockUsers("access.block_users") -> () {
        channel: Id,
        block: Vec<Id>,
        unblock: Vec<Id>,
    }
    /// Opens the conversation of exactly these people and the caller. The same
    /// people always get the same one.
    OpenDirect("access.open_direct") -> Id {
        users: Vec<Id>,
        /// A group, even if it is only two people.
        #[serde(default)]
        group: bool,
    }
    PinDirect("access.pin_direct") -> () {
        channel: Id,
        pinned: bool,
    }
    HideChannel("access.hide_channel") -> () {
        channel: Id,
        hidden: bool,
    }

    /// The client makes the code and keeps it. The server stores only a hash,
    /// also in the receipt, so nobody can read a working invite from the
    /// database. A link has 48 random hexadecimal digits. A code has 6 to 32
    /// letters, digits, dashes and underscores.
    CreateInvite("access.create_invite") -> Id {
        kind: InviteKind,
        code: String,
        /// Zero is unlimited. By default once for a code, unlimited for a link.
        #[serde(default)]
        max_uses: Option<i32>,
        /// By default a week.
        #[serde(default)]
        expires: Expiry,
        /// Only the account with this address can use the invite.
        #[serde(default)]
        email: Option<String>,
        #[serde(default)]
        note: Option<String>,
    }
    RevokeInvite("access.revoke_invite") -> () {
        invite: Id,
    }
    DeleteInvite("access.delete_invite") -> () {
        invite: Id,
    }
    /// Returns whether the account was new here.
    RedeemInvite("access.redeem_invite") -> bool {
        code: String,
    }
    /// Joins an open workspace, or an invite-only one with a verified address
    /// from the allowlist. Returns whether the account was new here.
    Join("access.join") -> bool {}
    AllowAddress("access.allow_address") -> Id {
        /// `sam@example.com`, or `@example.com` for a whole domain.
        pattern: String,
        #[serde(default)]
        note: Option<String>,
    }
    DisallowAddress("access.disallow_address") -> () {
        entry: Id,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "at", rename_all = "camelCase")]
pub enum Expiry {
    #[default]
    Week,
    Never,
    At(i64),
}

requests! { Query:
    GetSettings("access.settings") -> Settings {}
    /// The caller's own rights, or with `ManageRoles` anyone's.
    Explain("access.explain") -> Explanation {
        #[serde(default)]
        user: Option<Id>,
        scope: Scope,
    }
    GetChannel("access.channel") -> Channel {
        channel: Id,
    }
    /// The caller's channels without conversations, by ID.
    Channels("access.channels") -> Access {
        after: Option<Id>,
    }
    /// The caller's conversations, newest first.
    Directs("access.directs") -> Page<Channel> {
        before: Option<Cursor>,
    }
    /// How the caller arranges their channels: what they have hidden or pinned.
    Preferences("access.preferences") -> Arrangement {
        after: Option<Id>,
    }
    GetOverrides("access.overrides") -> Vec<Override> {
        scope: Scope,
    }
    /// Who has joined a channel.
    ChannelMembers("access.channel_members") -> Page<Id> {
        channel: Id,
        before: Option<Cursor>,
    }
    /// Who would be in a channel if the caller made it private at this moment: whoever has
    /// joined it or sits in its call, as far as they see it now, and the caller. For those who
    /// manage the channel.
    Staying("access.staying") -> Vec<Id> {
        channel: Id,
    }
    /// Everyone who can see a channel.
    Readers("access.readers") -> Vec<Id> {
        channel: Id,
    }
    /// The member directory, oldest first.
    Members("access.members") -> Page<MemberView> {
        after: Option<Cursor>,
    }
    /// Up to 300 at once. Those who aren't members are left out.
    MembersById("access.members_by_id") -> Vec<MemberView> {
        users: Vec<Id>,
    }
    /// The bans that apply now, newest first.
    Bans("access.bans") -> Page<Ban> {
        before: Option<Cursor>,
    }
    /// Newest first. Every filter that is set must match.
    Audit("access.audit") -> Page<AuditEntry> {
        #[serde(default)]
        actor: Option<Id>,
        /// A whole action such as `role.create`, or a group such as `role.`.
        #[serde(default)]
        action: Option<String>,
        #[serde(default)]
        from: Option<i64>,
        #[serde(default)]
        until: Option<i64>,
        #[serde(default)]
        before: Option<Cursor>,
    }
    Invites("access.invites") -> Page<Invite> {
        before: Option<Cursor>,
    }
    InspectInvite("access.inspect_invite") -> InvitePreview {
        code: String,
    }
    Allowlist("access.allowlist") -> Vec<AllowedAddress> {}
    /// Where the caller stands before joining.
    GetJoining("access.joining") -> Joining {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_permission_keeps_its_place_from_1x() {
        // `packages/core/src/permissions.ts` is the original.
        let source = include_str!("../../../../packages/core/src/permissions.ts");
        let mut found = 0;
        for line in source.lines() {
            let Some((name, bit)) = line.trim().split_once(": 1n << ") else {
                continue;
            };
            let bit: u8 = bit.trim_end_matches("n,").parse().unwrap();
            let permission = Permission::ALL[usize::from(bit)];
            assert_eq!(
                (format!("{permission:?}"), permission as u8),
                (name.into(), bit)
            );
            found += 1;
        }
        assert_eq!(found, 50);
        assert_eq!(Permission::ALL.len(), 51);
    }

    #[test]
    fn a_mask_travels_as_a_string_and_keeps_every_bit() {
        for bits in [0, 1, 1 << 53, u64::MAX] {
            let mask = Permissions::from_bits(bits);
            let json = serde_json::to_value(mask).unwrap();
            assert_eq!(json, bits.to_string());
            assert_eq!(serde_json::from_value::<Permissions>(json).unwrap(), mask);
        }
        for bad in [
            r#""""#,
            r#""+1""#,
            r#""-1""#,
            "1",
            r#""18446744073709551616""#,
        ] {
            assert!(serde_json::from_str::<Permissions>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_administrator_has_everything_except_the_explicit_grants() {
        let administrator = Permissions::of(&[Permission::Administrator]);
        for permission in Permission::ALL {
            let explicit = *permission == Permission::ModerateAudio;
            assert_eq!(administrator.has(*permission), !explicit, "{permission:?}");
            assert_eq!(Permissions::ALL.has(*permission), !explicit);
        }
        assert!(Permissions::EXPLICIT.has(Permission::ModerateAudio));
        // The end-call rule of 1.x, apart from the new grant.
        assert!(Permissions::of(&[Permission::MuteMembers]).ends_calls());
        assert!(Permissions::of(&[Permission::MoveMembers]).ends_calls());
        assert!(!Permissions::EXPLICIT.ends_calls());
    }

    #[test]
    fn a_code_means_the_same_however_it_is_typed() {
        let random = "0123456789abcdef".repeat(3);
        let random = random.as_str();
        for (input, code) in [
            ("abcd-efgh-jkmn", "ABCDEFGHJKMN"),
            (" ABCD efgh JKMN ", "ABCDEFGHJKMN"),
            ("aulora2026", "AU10RA2026"),
            (
                "https://team.example/invite/welcome-team?x=1",
                "WE1C0METEAM",
            ),
            (&random.to_uppercase(), random),
            (&format!("https://team.example/invite/{random}#a"), random),
            ("", ""),
        ] {
            assert_eq!(normalize_code(input), code, "{input}");
        }
    }

    #[test]
    fn a_channel_link_leads_back_to_its_workspace() {
        let id = Id::new("jd7a").unwrap();
        let link = channel_link("https://team.example/", &id);
        assert_eq!(link, "https://team.example/?channel=jd7a");
        assert_eq!(
            parse_channel_link(&link),
            Some(("https://team.example", id))
        );
        for bad in [
            "https://team.example/",
            "https://team.example/?channel=a/b",
            "https://me@team.example/?channel=a",
            "https://team.example/x?channel=a",
            "javascript:x?channel=a",
        ] {
            assert_eq!(parse_channel_link(bad), None, "{bad}");
        }
    }
}
