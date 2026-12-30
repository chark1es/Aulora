//! What the server means, in words that every app shares.

use aulora_api::{
    Id,
    access::{
        Addon, Decision, Invite, InviteMail, InviteStatus, Permission, Scope, Source, Target,
    },
    administration::{Backups, KeyHealth, Level},
    bots,
    licensing::LicenseState,
    operations::{BackupState, UpdatePhase, UpdateProvider, Updates},
    people::Choice,
};

/// In the list of bans, for somebody who has deleted their account since.
pub const DELETED_ACCOUNT: &str = "A deleted account";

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

/// Why someone has a right, or hasn't. `role` and `person` say what one of them is called.
pub fn because(
    decision: &Decision,
    role: impl Fn(&Id) -> String,
    person: impl Fn(&Id) -> String,
) -> String {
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
                Target::Member(id) => person(id),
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

/// What became of its mail, if it has one.
pub fn invite_mail(invite: &Invite) -> Option<String> {
    let works = invite.status == InviteStatus::Active;
    Some(match invite.mail.as_ref()? {
        InviteMail::Waiting { reason: None } => "The mail is on its way out.".into(),
        InviteMail::Waiting {
            reason: Some(reason),
        } => format!("The mail didn’t go out yet, and there will be another try. {reason}"),
        InviteMail::Sent => "The mail relay has taken the mail.".into(),
        InviteMail::Failed { reason } if works => {
            format!("The mail wasn’t sent. The link still works. {reason}")
        }
        InviteMail::Failed { reason } => format!("The mail wasn’t sent. {reason}"),
    })
}

#[test]
fn only_an_invite_that_works_says_so_below_its_mail() {
    let words = |status: &str, mail: serde_json::Value| {
        let invite = serde_json::json!({"id": "i", "kind": "email", "status": status,
            "createdBy": "mira", "createdAt": 0, "note": null, "hint": "abcd",
            "email": "sam@example.com", "mail": mail, "maxUses": 1, "uses": 0, "expiresAt": null,
            "redemptions": []});
        invite_mail(&serde_json::from_value(invite).unwrap())
    };
    let failed = serde_json::json!({"state": "failed", "reason": "Nobody answers."});
    let works = words("active", failed.clone()).unwrap();
    assert!(works.contains("The link still works."), "{works}");
    let over = words("revoked", failed).unwrap();
    assert_eq!(over, "The mail wasn’t sent. Nobody answers.");
    assert_eq!(words("active", serde_json::Value::Null), None);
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

pub fn key(health: KeyHealth) -> &'static str {
    match health {
        KeyHealth::Ready => "Works",
        KeyHealth::Unproven => "Nothing has shown yet that it is the right one",
        KeyHealth::Blocked => "Can’t be used",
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

/// Why nobody can switch the nightly backups here. Nothing if an owner can.
pub fn fixed_nights(backups: &Backups) -> Option<&'static str> {
    if backups.can_switch {
        None
    } else if backups.nightly {
        // One from before this could be changed in an app.
        Some("This server can’t change that from here. Update it first.")
    } else {
        Some(
            "Whoever runs this server has turned them off with BACKUP_ENABLED, so they can’t be \
             turned on here.",
        )
    }
}

/// For a bot of 1.x that the old server ran, and that nothing runs since the move.
pub const STANDS_STILL: &str = "This bot has stood still since the move from 1.x. Deploy it here, \
    or start its program elsewhere with its token.";

/// Why a bot, or a part of it, stopped, and what to do. Nothing if nobody has to do anything.
pub fn lost(bot: &bots::Bot) -> Option<&'static str> {
    use bots::Lost;
    let has = |what| bot.lost.contains(&what);
    Some(match (has(Lost::Token), has(Lost::Code)) {
        (false, false) => return None,
        (true, false) => {
            "Its token stopped, because whoever made it has left, or can’t do or read everything \
             any more that the bot does. Make a new one for its program."
        }
        (false, true) => {
            "It doesn’t run here any more, because whoever deployed it has left, or can’t do or \
             read everything any more that the bot does. Look at its code and deploy it again."
        }
        (true, true) => {
            "Its token and its code stopped, because whoever made or deployed them has left, or \
             can’t do or read everything any more that the bot does. Make a new token, or look at \
             its code and deploy it again."
        }
    })
}

/// For a webhook whose address stopped.
pub const WEBHOOK_LOST: &str = "Its address stopped, because whoever made it has left or can’t \
    see the channel any more. Make a new one for the program that posts there";

/// What ends with a membership, for the question before somebody is removed or banned.
pub const THEIRS_STOPS: &str = "Bot tokens, webhook addresses, and links for invites and guests \
    that they made stop working, and so do bots that they deployed.";

/// What somebody should know before they give a right. Its name says the rest.
pub fn about_right(permission: Permission) -> Option<&'static str> {
    match permission {
        Permission::ManageBots => {
            Some("They can read what a bot’s program prints, which may contain messages.")
        }
        _ => None,
    }
}

/// For a page about a bot, before somebody is refused.
pub const NOT_THROUGH_A_BOT: &str = "Whoever has a bot’s token or writes its code can do what the \
    bot can. So that takes somebody who can see, read and manage as much in every channel as the \
    bot. With another token or program, a bot leaves the conversations, private boards and files \
    that they aren’t in.";

/// Before somebody deploys the revision that runs already, because whoever did it leaves.
pub const TAKE_OVER: &str = "It goes on running, and from then on it is yours. So it doesn’t stop \
    when whoever deployed it leaves. The bot leaves the conversations, private boards and files \
    that you aren’t in, and its log is emptied if you held nothing of it before.";

/// Beside what a bot's program wrote.
pub const A_LOG_CAN_QUOTE: &str = "This can quote everything that the bot reads, also from \
    conversations, private boards and files that you aren’t in. It is emptied when the bot gets a \
    token or program from somebody else.";

/// How new versions come to this server, and where that is changed. No app can change it.
/// Nothing while the server doesn't know.
pub fn how_updates_come(updates: &Updates) -> Option<&'static str> {
    match updates.provider {
        UpdateProvider::Coolify => Some(
            "Coolify downloads a new version when it installs it, and an owner starts that here.",
        ),
        UpdateProvider::Host if !updates.connected => None,
        UpdateProvider::Host if updates.automatic => Some(
            "New versions are downloaded by themselves, and only installed when an owner says so. \
             Whoever runs this server can change that there, with AULORA_AUTO_UPDATE.",
        ),
        UpdateProvider::Host => Some(
            "New versions are only downloaded when an owner asks for it. Whoever runs this server \
             can change that there, with AULORA_AUTO_UPDATE.",
        ),
    }
}

/// Which version is there, beside the one that runs.
pub fn newest_version(updates: &Updates) -> String {
    match &updates.latest_version {
        Some(latest) if *latest != updates.current_version => format!("{latest} is there"),
        Some(_) => "The newest one".into(),
        None if updates.checked_at.is_some() => "Nobody has found a newer one".into(),
        None => "Nobody has looked for a newer one yet".into(),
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
        "instance.backups.update" => "Switched the nightly backups",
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
        "webhook.token.revoke" => "Stopped a webhook’s address",
        "webhook.token.rotate" => "Replaced a webhook’s address",
        "webhook.update" => "Changed a webhook",
        other => other,
    }
}
