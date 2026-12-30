//! Who may do what: the workspace, members, roles, channels, invitations and
//! the audit log.
//!
//! **For other features.** In a command, call [`require`] first, before you
//! lock rows of your own. It keeps the answer true until the commit. In a view,
//! call [`allowed`]. A command that changes policy itself calls [`change`]
//! instead, before anything else. `readers_of` and `visible_channels` answer
//! for many people or channels at once.
mod account;
mod audit;
mod channels;
mod codes;
mod directs;
mod invites;
mod marks;
mod members;
mod owners;
mod policy;
mod roles;
mod seal;
mod settings;
mod store;
mod stream;
#[cfg(test)]
mod tests;
mod views;

// Some of these wait for the features that will call them.
#[allow(unused_imports)]
pub(crate) use account::{
    account_created, account_deleted, claim_owner, email_changed, may_register, name_bot,
    remove_bot, save_bot,
};
#[allow(unused_imports)]
pub(crate) use aulora_api::access::{Permission, Permissions, Scope};
pub(crate) use channels::join_to_hear;
#[allow(unused_imports)]
pub(crate) use codes::CodeKey;
pub(crate) use directs::{bot_leaves, bot_left};
pub(crate) use invites::{counts as invite_counts, mailed as invite_mailed};
pub(crate) use marks::{Way, keep_out, refuse_banned};
#[allow(unused_imports)]
pub(crate) use settings::{
    addon_on, for_legacy, load as settings, require_addon, set_logo, switched_off, welcome,
};
#[allow(unused_imports)]
pub(crate) use store::{
    At, ENTERS, Member, SHOWS, allowed, change, compare, effective, enter, hold, insiders_of, look,
    member, members_among, participant, participates, readable_channels, readers_of, require,
    require_owner, viewers_of, visible_channels,
};
pub(crate) use stream::superseded;
pub(crate) use views::{PAGE, browse, members as member_views, page, position};

use crate::{Ctx, Error, Module, Result, new_id};
use aulora_api::{Id, access as api};
use serde_json::{Value, json};

pub fn module() -> Module {
    Module::new()
        .migration(
            200,
            "access",
            include_str!("../../migrations/0200_access.sql"),
        )
        .migration(
            201,
            "invite codes",
            include_str!("../../migrations/0201_invite_codes.sql"),
        )
        .migration(
            202,
            "invite mail",
            include_str!("../../migrations/0202_invite_mail.sql"),
        )
        .migration(
            203,
            "conversations that a bot has left",
            include_str!("../../migrations/0203_bots_leave.sql"),
        )
        .migration(
            204,
            "bans of deleted accounts",
            include_str!("../../migrations/0204_ban_marks.sql"),
        )
        .sealed("channels", "name", seal::NAME, "''")
        .sealed("channels", "topic", seal::TOPIC, "''")
        .sealed("invite_secret", "sealed", codes::SCOPE, "''")
        .stream::<stream::Workspace>()
        .stream::<stream::User>()
        .job::<audit::Sweep>()
        .cleanup::<account::Personal>()
        .command::<api::UpdateWorkspace>()
        .command::<api::UpdateSettings>()
        .command::<api::SetAddon>()
        .command::<api::Promote>()
        .command::<api::Demote>()
        .command::<api::CreateRole>()
        .command::<api::UpdateRole>()
        .command::<api::SetRolePermissions>()
        .command::<api::ArrangeRoles>()
        .command::<api::DeleteRole>()
        .command::<api::AssignRole>()
        .command::<api::UnassignRole>()
        .command::<api::SetNickname>()
        .command::<api::TimeOut>()
        .command::<api::Kick>()
        .command::<api::BanUser>()
        .command::<api::Unban>()
        .command::<api::CreateCategory>()
        .command::<api::RenameCategory>()
        .command::<api::ArrangeCategories>()
        .command::<api::DeleteCategory>()
        .command::<api::SetOverrides>()
        .command::<api::ClearOverride>()
        .command::<api::CreateChannel>()
        .command::<api::UpdateChannel>()
        .command::<api::ArchiveChannel>()
        .command::<api::ArrangeChannels>()
        .command::<api::MoveChannel>()
        .command::<api::SetPrivate>()
        .command::<api::AddChannelMember>()
        .command::<api::RemoveChannelMember>()
        .command::<api::JoinChannel>()
        .command::<api::LeaveChannel>()
        .command::<api::BlockUsers>()
        .command::<api::OpenDirect>()
        .command::<api::PinDirect>()
        .command::<api::HideChannel>()
        .command::<api::CreateInvite>()
        .command::<api::RevokeInvite>()
        .command::<api::DeleteInvite>()
        .command::<api::RedeemInvite>()
        .command::<api::Join>()
        .command::<api::AllowAddress>()
        .command::<api::DisallowAddress>()
        .query::<api::GetSettings>()
        .query::<api::Explain>()
        .query::<api::GetChannel>()
        .query::<api::Channels>()
        .query::<api::Directs>()
        .query::<api::Preferences>()
        .query::<api::GetOverrides>()
        .query::<api::ChannelMembers>()
        .query::<api::Staying>()
        .query::<api::Readers>()
        .query::<api::Members>()
        .query::<api::MembersById>()
        .query::<api::Bans>()
        .query::<api::Audit>()
        .query::<api::Invites>()
        .query::<api::InspectInvite>()
        .query::<api::Allowlist>()
        .query::<api::GetJoining>()
}

/// Records who did what. The actor is the caller, or the server itself in a
/// job. Put IDs and settings in `metadata`, never content, codes or keys.
pub(crate) async fn audit(
    ctx: &mut Ctx,
    action: &str,
    target: Option<&Id>,
    metadata: Value,
) -> Result<()> {
    let actor = ctx.user().ok();
    audit_as(ctx, actor.as_ref(), action, target, metadata).await
}

/// The same for a tool that acts for someone who isn't signed in at the moment.
pub(crate) async fn audit_as(
    ctx: &mut Ctx,
    actor: Option<&Id>,
    action: &str,
    target: Option<&Id>,
    metadata: Value,
) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO audit_log (id, actor, action, target, metadata, at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(new_id(now).as_str())
    .bind(actor.map(Id::as_str))
    .bind(action)
    .bind(target.map(Id::as_str))
    .bind(metadata)
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Opens a command that changes policy: takes the lock, then checks access.
async fn manage(ctx: &mut Ctx, permission: Permission, scope: &Scope) -> Result<Member> {
    let (user, now) = (ctx.user()?, ctx.now);
    change(ctx.db()).await?;
    allowed(ctx.db(), &user, permission, scope, now).await
}

const WORKSPACE: &str = "workspace";

fn user_stream(user: &Id) -> String {
    format!("user:{user}")
}

/// Anyone's rights may have changed. Every reader gets their own again.
fn everyone_changed(ctx: &mut Ctx) {
    ctx.emit(WORKSPACE, "access", json!({}));
    ctx.access_changed(None);
}

/// Only this account's rights changed.
fn someone_changed(ctx: &mut Ctx, user: &Id) {
    ctx.emit(user_stream(user), "access", json!({}));
    ctx.access_changed(Some(user));
}

/// This account has other conversations than before. It gets all that is its own again.
fn conversations_changed(ctx: &mut Ctx, user: &Id) {
    ctx.emit(user_stream(user), "own", json!({}));
}

fn member_changed(ctx: &mut Ctx, user: &Id) {
    ctx.emit(WORKSPACE, "member", json!({"id": user}));
}

fn channel_changed(ctx: &mut Ctx, channel: &str) {
    ctx.emit(WORKSPACE, "channel", json!({"id": channel}));
}

/// Text that people typed: trimmed, not empty, and short enough. Only a topic
/// may have more than one line.
pub(crate) fn text(value: &str, what: &str, max: usize, lines: bool) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::invalid(format!("{what} can't be empty.")));
    }
    if value.chars().count() > max {
        return Err(Error::invalid(format!(
            "{what} can have at most {max} characters."
        )));
    }
    if value
        .chars()
        .any(|c| c.is_control() && !(lines && c == '\n'))
    {
        return Err(Error::invalid(format!(
            "{what} has characters that can't be shown."
        )));
    }
    Ok(value.into())
}

/// The same for text that may be missing. Blank counts as missing.
pub(crate) fn maybe(
    value: Option<&str>,
    what: &str,
    max: usize,
    lines: bool,
) -> Result<Option<String>> {
    match value {
        Some(value) if !value.trim().is_empty() => text(value, what, max, lines).map(Some),
        _ => Ok(None),
    }
}

/// Puts the named rows in the asked order, in the places that they hold now.
/// Everything else stays where it is, also rows that the caller can't see.
/// `None` if a name is repeated or isn't there.
fn rearrange(rows: &[String], wanted: &[Id]) -> Option<Vec<String>> {
    let named: std::collections::HashSet<&str> = wanted.iter().map(Id::as_str).collect();
    let held = rows
        .iter()
        .filter(|row| named.contains(row.as_str()))
        .count();
    if named.len() != wanted.len() || held != wanted.len() {
        return None;
    }
    let mut next = wanted.iter();
    rows.iter()
        .map(|row| {
            if named.contains(row.as_str()) {
                next.next().map(|id| id.as_str().to_owned())
            } else {
                Some(row.clone())
            }
        })
        .collect()
}
