//! What the server means, in words that every app shares.

use aulora_account::Lists;
use aulora_api::{
    Id,
    access::{Addon, Decision, InviteMail, InviteStatus, Permission, Scope, Source, Target},
    administration::{Level, Storage},
    bots,
    licensing::LicenseState,
    operations::{BackupState, UpdatePhase},
    people::Choice,
};

/// Every right that can be given, in groups and in the order in which people look for them.
/// The retired ones aren't here.
pub const RIGHTS: [(&str, &[(Permission, &str)]); 7] = {
    use Permission as P;
    [
        (
            "Workspace",
            &[
                (P::Administrator, "Do everything (administrator)"),
                (P::ManageWorkspace, "Change the workspace and its settings"),
                (P::ManageRoles, "Manage roles"),
                (P::ManageChannels, "Manage channels and categories"),
                (P::ViewAuditLog, "Read the audit log"),
                (P::ManageBots, "Manage bots"),
                (P::ManageWebhooks, "Manage webhooks"),
            ],
        ),
        (
            "People",
            &[
                (P::CreateInvites, "Invite people"),
                (P::DeleteInvites, "Revoke and delete invites"),
                (P::Kick, "Remove people"),
                (P::Ban, "Ban people"),
                (P::Timeout, "Give people a timeout"),
                (P::ChangeOwnNickname, "Change their own nickname"),
                (P::ManageNicknames, "Change other people’s nicknames"),
            ],
        ),
        (
            "Chat",
            &[
                (P::ViewChannel, "See channels"),
                (P::ReadHistory, "Read messages"),
                (P::SendMessages, "Send messages"),
                (P::SendInThreads, "Reply in threads"),
                (P::CreateThreads, "Start threads"),
                (P::AttachFiles, "Attach files"),
                (P::AddReactions, "Add reactions"),
                (P::MentionEveryone, "Mention @everyone and @here"),
                (P::ManageMessages, "Edit and delete other people’s messages"),
                (P::PinMessages, "Pin messages"),
            ],
        ),
        (
            "Calls",
            &[
                (P::Connect, "Join calls"),
                (P::Speak, "Speak in calls"),
                (P::UseVideo, "Use a camera in calls"),
                (P::Stream, "Share a screen in calls"),
                (P::MuteMembers, "End calls"),
                (P::ModerateAudio, "Mute people in calls"),
            ],
        ),
        (
            "Meetings",
            &[
                (P::ViewScheduledCalls, "See scheduled calls"),
                (P::ScheduleCalls, "Schedule calls"),
                (P::ManageScheduledCalls, "Manage all scheduled calls"),
                (P::CreateGuestLinks, "Invite guests to calls"),
                (P::ManageGuestAccess, "Manage guests"),
                (P::StartTranscription, "Start transcripts"),
                (P::ViewTranscripts, "Read transcripts"),
                (P::ManageTranscription, "Manage transcripts"),
            ],
        ),
        (
            "Boards",
            &[
                (P::ViewKanban, "See boards"),
                (P::EditKanban, "Edit cards"),
                (P::CommentKanban, "Comment on cards"),
                (P::ManageKanban, "Manage boards"),
            ],
        ),
        (
            "Notes",
            &[
                (P::ViewNotes, "Read notes"),
                (P::CreateNotes, "Create notes"),
                (P::EditNotes, "Edit notes"),
                (P::DeleteNotes, "Delete notes"),
                (P::ManageNotes, "Manage notes"),
            ],
        ),
    ]
};

/// Those that a channel or a category can change for its own members and roles.
pub const PLACE_RIGHTS: [Permission; 16] = [
    Permission::ViewChannel,
    Permission::ReadHistory,
    Permission::SendMessages,
    Permission::SendInThreads,
    Permission::CreateThreads,
    Permission::AttachFiles,
    Permission::AddReactions,
    Permission::MentionEveryone,
    Permission::ManageMessages,
    Permission::PinMessages,
    Permission::ManageChannels,
    Permission::Connect,
    Permission::Speak,
    Permission::UseVideo,
    Permission::Stream,
    Permission::MuteMembers,
];

pub fn right(permission: Permission) -> &'static str {
    let mut all = RIGHTS.iter().flat_map(|(_, rights)| rights.iter());
    let found = all.find(|(right, _)| *right == permission);
    found.map_or("A right that nobody can give any more", |(_, words)| *words)
}

/// Why someone has a right, or hasn't.
pub fn because(decision: &Decision, lists: &Lists) -> String {
    let role = |id: &Id| {
        let mut roles = lists.roles().iter();
        let role = roles.find(|role| role.id == *id);
        role.map_or("a role that is gone", |role| role.name.as_str())
    };
    match &decision.by {
        Source::Nobody => "No role gives it.".into(),
        Source::NotMember => "They aren’t in this workspace.".into(),
        Source::Owner => "Owners have it.".into(),
        Source::Administrator { role: id } => format!("Administrator, from {}.", role(id)),
        Source::Bot => "From the bot’s own rights.".into(),
        Source::Role { role: id } => format!("From the role {}.", role(id)),
        Source::Override { scope, target } => {
            let place = match scope {
                Scope::Workspace => "the workspace",
                Scope::Category(_) => "the category",
                Scope::Channel(_) => "the channel",
            };
            let whom = match target {
                Target::Role(id) => role(id),
                Target::Member(id) => lists.called(id),
            };
            let what = if decision.allowed {
                "Allowed"
            } else {
                "Refused"
            };
            format!("{what} in {place}, for {whom}.")
        }
    }
}

pub fn addon(addon: Addon) -> &'static str {
    match addon {
        Addon::Kanban => "Boards",
        Addon::Notes => "Notes",
        Addon::ScheduledCalls => "Scheduled calls",
        Addon::GuestCalls => "Guests in calls",
        Addon::Transcription => "Transcripts",
        Addon::Github => "GitHub",
        Addon::Calendar => "Calendar",
        Addon::Drive => "Google Drive",
    }
}

pub const ADDONS: [Addon; 8] = [
    Addon::Kanban,
    Addon::Notes,
    Addon::ScheduledCalls,
    Addon::GuestCalls,
    Addon::Transcription,
    Addon::Github,
    Addon::Calendar,
    Addon::Drive,
];

pub const CHOICES: [Choice; 4] = [
    Choice::Automatic,
    Choice::Idle,
    Choice::Dnd,
    Choice::Invisible,
];

pub fn choice(choice: Choice) -> &'static str {
    match choice {
        Choice::Automatic => "Follow my devices",
        Choice::Idle => "Away",
        Choice::Dnd => "Do not disturb",
        Choice::Invisible => "Appear offline",
    }
}

pub fn invite(status: InviteStatus) -> &'static str {
    match status {
        InviteStatus::Active => "Works",
        InviteStatus::Revoked => "Revoked",
        InviteStatus::Expired => "Expired",
        InviteStatus::Exhausted => "Used up",
    }
}

pub fn invite_mail(mail: &InviteMail) -> String {
    match mail {
        InviteMail::Waiting { reason: None } => "The mail is on its way out.".into(),
        InviteMail::Waiting {
            reason: Some(reason),
        } => format!("The mail didn’t go out yet, and there will be another try. {reason}"),
        InviteMail::Sent => "The mail relay has taken the mail.".into(),
        InviteMail::Failed { reason } => {
            format!("The mail wasn’t sent. The link still works. {reason}")
        }
    }
}

pub fn bot(status: bots::Status) -> &'static str {
    match status {
        bots::Status::Stopped => "Stopped",
        bots::Status::Starting => "Starting",
        bots::Status::Running => "Running",
        bots::Status::Crashed => "Crashed",
    }
}

pub fn level(level: Level) -> &'static str {
    match level {
        Level::Ok => "Works",
        Level::Warning => "Needs attention",
        Level::Broken => "Broken",
        Level::Off => "Not set up",
    }
}

pub fn backup(state: BackupState) -> &'static str {
    match state {
        BackupState::Requested => "Waiting for the backup runner",
        BackupState::Running => "Running",
        BackupState::Succeeded => "Complete",
        BackupState::Incomplete => "Complete, without files that the server had lost before",
        BackupState::Failed => "Failed",
    }
}

pub fn update(phase: UpdatePhase) -> &'static str {
    match phase {
        UpdatePhase::Idle => "Nothing to do",
        UpdatePhase::Checking => "Looking for a new version",
        UpdatePhase::Downloading => "Downloading",
        UpdatePhase::Ready => "Ready to install",
        UpdatePhase::Installing => "Installing",
    }
}

pub fn license(state: LicenseState) -> &'static str {
    match state {
        LicenseState::Unlicensed => "No license key",
        LicenseState::Active => "Active",
        LicenseState::Expired => "Expired",
        LicenseState::Invalid => "Not valid",
    }
}

/// What an entry of the audit log says that someone did. An action that this app doesn't
/// know stays as the server calls it.
pub fn action(action: &str) -> &str {
    match action {
        "account.claim" => "Proved the address of an account",
        "addons.setEnabled" => "Switched a part of Aulora on or off",
        "allowlist.add" => "Let an address join without an invite",
        "allowlist.join" => "Joined with a known address",
        "allowlist.remove" => "Removed an address from the list",
        "bot.create" => "Made a bot",
        "bot.delete" => "Deleted a bot",
        "bot.deploy" => "Deployed a bot",
        "bot.env" => "Changed a bot’s variables",
        "bot.files" => "Changed a bot’s code",
        "bot.mcp.token.create" => "Made a token for an AI client",
        "bot.mcp.token.revoke" => "Revoked a token of an AI client",
        "bot.permissions" => "Changed a bot’s rights",
        "bot.restart" => "Restarted a bot",
        "bot.token.revoke" => "Revoked a bot’s token",
        "bot.token.rotate" => "Replaced a bot’s token",
        "bot.undeploy" => "Stopped hosting a bot",
        "bot.update" => "Changed a bot",
        "category.create" => "Made a category",
        "category.delete" => "Deleted a category",
        "category.reorder" => "Moved categories",
        "category.update" => "Renamed a category",
        "channel.archive" => "Archived a channel",
        "channel.create" => "Made a channel",
        "channel.member.add" => "Let someone into a channel",
        "channel.member.remove" => "Removed someone from a channel",
        "channel.move" => "Moved a channel",
        "channel.rename" => "Renamed a channel",
        "channel.reorder" => "Moved channels",
        "channel.setBlocked" => "Changed who can’t see a channel",
        "channel.setPrivate" => "Made a channel private or public",
        "channel.setTopic" => "Changed a channel’s topic",
        "channel.unarchive" => "Restored a channel",
        "email.sendTest" => "Sent a test mail",
        "email.settings.update" => "Changed how mail is sent",
        "factor.recover" => "Removed someone’s second factor",
        "instance.authProviders.update" => "Switched ways to sign in",
        "instance.backup.request" => "Asked for a backup",
        "instance.env.override" => "Changed the server’s settings",
        "instance.env.reset" => "Reset the server’s settings",
        "instance.jobs.retry" => "Repeated work that had failed",
        "instance.license.clear" => "Removed the license key",
        "instance.license.set" => "Set the license key",
        "instance.storage.update" => "Changed the storage limits",
        "instance.update.request" => "Asked for an update",
        "invite.create" => "Made an invite",
        "invite.delete" => "Deleted an invite",
        "invite.redeem" => "Joined with an invite",
        "invite.revoke" => "Revoked an invite",
        "member.ban" => "Banned someone",
        "member.join" => "Joined",
        "member.kick" => "Removed someone",
        "member.nickname" => "Changed a nickname",
        "member.role.add" => "Gave someone a role",
        "member.role.remove" => "Took a role away",
        "member.timeout" => "Changed someone’s timeout",
        "member.unban" => "Lifted a ban",
        "owner.demote" => "Made an owner a member",
        "owner.promote" => "Made someone an owner",
        "role.create" => "Made a role",
        "role.delete" => "Deleted a role",
        "role.permissions" => "Changed what a role may do",
        "role.reorder" => "Moved roles",
        "role.update" => "Changed a role",
        "server.setLogo" => "Changed the logo",
        "server.updateBranding" => "Changed the workspace’s name or look",
        "server.updateSettings" => "Changed the workspace’s settings",
        "setup.claim" => "Became the first owner",
        "setup.claim.rejected" => "Someone failed to become the first owner",
        "webhook.create" => "Made a webhook",
        "webhook.delete" => "Deleted a webhook",
        "webhook.token.rotate" => "Replaced a webhook’s address",
        "webhook.update" => "Changed a webhook",
        other => other,
    }
}

/// No server takes a larger file, whatever its setting says.
pub const LARGEST: i64 = 16 << 30;
const UNITS: [(&str, i64); 3] = [("GiB", 1 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)];

/// The largest file that someone can really upload.
pub fn largest_upload(storage: &Storage) -> i64 {
    storage.max_upload_bytes.min(LARGEST)
}

/// A limit in the form in which [`parse_bytes`] reads it, without rounding it.
pub fn bytes(bytes: i64) -> String {
    if bytes == 0 {
        return "0".into();
    }
    let unit = UNITS.iter().find(|(_, size)| bytes % size == 0);
    unit.map_or_else(
        || format!("{bytes} bytes"),
        |(name, size)| format!("{} {name}", bytes / size),
    )
}

/// A limit as someone types it, such as `25 MB`, `1.5 GiB` or `4096`.
pub fn parse_bytes(text: &str) -> Option<i64> {
    let text = text.trim().to_lowercase();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let unit: i64 = match unit.trim() {
        "" | "b" | "byte" | "bytes" => 1,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        "k" | "kib" => 1 << 10,
        "m" | "mib" => 1 << 20,
        "g" | "gib" => 1 << 30,
        "t" | "tib" => 1 << 40,
        _ => return None,
    };
    if let Ok(whole) = number.parse::<i64>() {
        return whole.checked_mul(unit);
    }
    let bytes = (number.parse::<f64>().ok()? * unit as f64).round();
    // Beyond this a number like that isn't exact any more.
    (0. ..=9e15).contains(&bytes).then_some(bytes as i64)
}
