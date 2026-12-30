//! What identity and bots report about accounts, and how anyone becomes a member.
use super::{
    Permissions, audit, audit_as, conversations_changed, invites, marks, member_changed, settings,
    someone_changed,
    store::{self, bits, change},
    views,
};
use crate::{
    Cleanup, Ctx, Error, Result,
    identity::{group_role_map, ways_in},
    new_id, notifications,
};
use aulora_api::{
    Code, Id,
    access::{EVERYONE, Permission, Settings},
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeMap, BTreeSet};

/// What everyone may do in a new workspace, as in 1.x without its retired bit.
const BASELINE: Permissions = Permissions::of(&[
    Permission::ViewChannel,
    Permission::SendMessages,
    Permission::SendInThreads,
    Permission::CreateThreads,
    Permission::AttachFiles,
    Permission::AddReactions,
    Permission::ReadHistory,
    Permission::ChangeOwnNickname,
    Permission::Connect,
    Permission::Speak,
    Permission::Stream,
    Permission::UseVideo,
    Permission::ViewKanban,
    Permission::CommentKanban,
    Permission::ViewNotes,
    Permission::CreateNotes,
    Permission::EditNotes,
    Permission::ViewScheduledCalls,
]);

pub(super) fn normal_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Whether someone may create an account with this address. Until the first
/// owner has claimed the server nobody may, and the claim itself doesn't ask.
///
/// It says nothing about bans, because it is also asked before the address is proven.
/// [`marks::refuse_banned`] does, when the account is made.
pub(crate) async fn may_register(db: &mut PgConnection, email: &str, _now: i64) -> Result<()> {
    let refuse = |message: &str| Err(Error::new(Code::Denied, message));
    if !settings::claimed(db).await? {
        return refuse("This server has no owner yet.");
    }
    let settings = settings::load(db).await?;
    if !settings.signup_enabled {
        return refuse("This workspace doesn't take new accounts.");
    }
    let email = normal_email(email);
    let domain = email.rsplit_once('@').map_or("", |(_, domain)| domain);
    let domains = &settings.allowed_email_domains;
    if !domains.is_empty() && !domains.iter().any(|allowed| allowed == domain) {
        return refuse("This workspace doesn't take new accounts with that address.");
    }
    Ok(())
}

async fn save_address(db: &mut PgConnection, user: &Id, email: &str, verified: bool) -> Result<()> {
    sqlx::query(
        "INSERT INTO addresses (user_id, email, verified) VALUES ($1, $2, $3)
         ON CONFLICT (user_id) DO UPDATE SET email = $2, verified = $3",
    )
    .bind(user.as_str())
    .bind(normal_email(email))
    .bind(verified)
    .execute(db)
    .await?;
    Ok(())
}

/// A new account. In an open workspace it becomes a member at once, with the
/// roles that its identity provider's groups stand for.
pub(crate) async fn account_created(
    ctx: &mut Ctx,
    user: &Id,
    email: &str,
    email_verified: bool,
    groups: &[String],
) -> Result<()> {
    change(ctx.db()).await?;
    save_address(ctx.db(), user, email, email_verified).await?;
    if !settings::claimed(ctx.db()).await? || settings::load(ctx.db()).await?.invite_only {
        return Ok(());
    }
    if admit(ctx, user).await? {
        audit_as(
            ctx,
            Some(user),
            "member.join",
            Some(user),
            json!({"via": "sign-up"}),
        )
        .await?;
    }
    if groups.is_empty() {
        return Ok(());
    }
    let map = group_role_map(ctx).await?;
    for name in role_names(&map, groups) {
        let role = role_named(ctx, &name).await?;
        sqlx::query("INSERT INTO member_roles VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(user.as_str())
            .bind(&role)
            .execute(ctx.db())
            .await?;
    }
    Ok(())
}

/// The role names that the operator's map gives these groups. A group that the
/// map doesn't name gives nothing.
fn role_names(map: &BTreeMap<String, Vec<String>>, groups: &[String]) -> BTreeSet<String> {
    groups
        .iter()
        .filter_map(|group| map.get(group))
        .flatten()
        .filter(|name| *name != EVERYONE)
        .cloned()
        .collect()
}

/// Finds a role by name or ID. A missing one is created at the bottom without
/// any permission, so a mapping alone never grants something.
async fn role_named(ctx: &mut Ctx, name: &str) -> Result<String> {
    let found = sqlx::query_scalar::<_, String>(
        "SELECT id FROM roles WHERE (name = $1 OR id = $1) AND id <> $2
         ORDER BY position, id LIMIT 1",
    )
    .bind(name)
    .bind(EVERYONE)
    .fetch_optional(ctx.db())
    .await?;
    if let Some(id) = found {
        return Ok(id);
    }
    let id = ctx.new_id();
    sqlx::query("UPDATE roles SET position = position + 1 WHERE id <> $1")
        .bind(EVERYONE)
        .execute(ctx.db())
        .await?;
    sqlx::query("INSERT INTO roles (id, name, position, permissions) VALUES ($1, $2, 1, 0)")
        .bind(id.as_str())
        .bind(name)
        .execute(ctx.db())
        .await?;
    audit(
        ctx,
        "role.create",
        Some(&id),
        json!({"name": name, "via": "group"}),
    )
    .await?;
    ctx.emit(super::WORKSPACE, "roles", json!({}));
    Ok(id.into())
}

/// Identity calls this when an address changes or becomes verified. It needs no
/// policy lock, because an address only matters to someone who joins later. It
/// must not take one: identity holds the account's row here, and a deletion
/// locks policy before that row.
pub(crate) async fn email_changed(
    ctx: &mut Ctx,
    user: &Id,
    email: &str,
    verified: bool,
) -> Result<()> {
    save_address(ctx.db(), user, email, verified).await
}

/// Makes the account a member. Returns false if it already was. A ban that
/// still applies refuses it. The caller holds the policy lock.
pub(super) async fn admit(ctx: &mut Ctx, user: &Id) -> Result<bool> {
    let now = ctx.now;
    if store::person(ctx.db(), user, now).await?.banned {
        return Err(marks::banned());
    }
    let ways = ways_in(ctx.db(), user).await?;
    marks::refuse_banned(ctx, Some(user), &ways).await?;
    let added = sqlx::query(
        "INSERT INTO members (user_id, joined_at) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(user.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    if added.rows_affected() == 0 {
        return Ok(false);
    }
    member_changed(ctx, user);
    someone_changed(ctx, user);
    // Whoever comes back finds their conversations again.
    conversations_changed(ctx, user);
    Ok(true)
}

/// The first owner takes an unclaimed server and names the workspace. A second
/// claim is a conflict.
pub(crate) async fn claim_owner(ctx: &mut Ctx, user: &Id, workspace: &str) -> Result<()> {
    change(ctx.db()).await?;
    let now = ctx.now;
    let claimed =
        sqlx::query("UPDATE workspace SET id = $1, claimed_at = $2, name = $3 WHERE id IS NULL")
            .bind(new_id(now).as_str())
            .bind(now)
            .bind(workspace)
            .execute(ctx.db())
            .await?;
    if claimed.rows_affected() == 0 {
        return Err(Error::conflict("This server already has an owner."));
    }
    let settings = Settings {
        audit_days: Some(settings::AUDIT_DAYS),
        ..settings::load(ctx.db()).await?
    };
    settings::save(ctx.db(), &settings).await?;
    sqlx::query(
        "INSERT INTO roles (id, name, position, permissions) VALUES ($1, $1, 0, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(EVERYONE)
    .bind(bits(BASELINE))
    .execute(ctx.db())
    .await?;
    sqlx::query("INSERT INTO members (user_id, owner, joined_at) VALUES ($1, true, $2)")
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    audit_as(ctx, Some(user), "setup.claim", Some(user), json!({})).await?;
    member_changed(ctx, user);
    someone_changed(ctx, user);
    conversations_changed(ctx, user);
    Ok(())
}

/// Whether an owner other than this one still has a working account.
pub(super) async fn another_owner(db: &mut PgConnection, user: &Id) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM members m JOIN users u ON u.id = m.user_id
         WHERE m.owner AND u.disabled_at IS NULL AND m.user_id <> $1)",
    )
    .bind(user.as_str())
    .fetch_one(db)
    .await?)
}

/// Ends the membership of an account that is being deleted. It refuses for the
/// last owner, so call it in the transaction of the deletion, which then rolls
/// back as a whole. 1.x needed reservations and a repair job for this.
pub(crate) async fn account_deleted(ctx: &mut Ctx, user: &Id) -> Result<()> {
    change(ctx.db()).await?;
    // From the row itself: identity may have disabled the account already.
    let owner = sqlx::query_scalar::<_, bool>("SELECT owner FROM members WHERE user_id = $1")
        .bind(user.as_str())
        .fetch_optional(ctx.db())
        .await?;
    let Some(owner) = owner else {
        return Ok(());
    };
    if owner {
        if !another_owner(ctx.db(), user).await? {
            return Err(Error::conflict(
                "You are the only owner. Make another member an owner before you delete your account.",
            ));
        }
        let metadata = json!({"reason": "account-deletion"});
        audit_as(ctx, Some(user), "owner.demote", Some(user), metadata).await?;
        ctx.emit(super::WORKSPACE, "workspace", json!({}));
    }
    end_membership(ctx, user).await
}

/// Removes the member with their roles and channels. Conversations stay: they
/// also belong to the others, and nobody outside the workspace can read them. What they
/// could go on using from outside ends here too, see [`Cleanup::left`].
pub(super) async fn end_membership(ctx: &mut Ctx, user: &Id) -> Result<()> {
    sqlx::query(
        "DELETE FROM channel_members m USING channels c
         WHERE m.user_id = $1 AND c.id = m.channel_id AND c.dm_key IS NULL",
    )
    .bind(user.as_str())
    .execute(ctx.db())
    .await?;
    notifications::left(ctx, &[user.to_string()], None).await?;
    sqlx::query("DELETE FROM members WHERE user_id = $1")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    invites::left(ctx, user).await?;
    ctx.member_left(user).await?;
    member_changed(ctx, user);
    someone_changed(ctx, user);
    Ok(())
}

/// Removes what only mattered to a deleted account.
pub(super) struct Personal;
impl Cleanup for Personal {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        for sql in [
            "DELETE FROM channel_preferences WHERE user_id = $1",
            "DELETE FROM addresses WHERE user_id = $1",
        ] {
            sqlx::query(sql)
                .bind(user.as_str())
                .execute(ctx.db())
                .await?;
        }
        Ok(())
    }
}

/// Creates or changes a bot's membership. A bot never gets the everyone role:
/// it holds exactly `grants`, in `channels` or, with `None`, wherever they
/// reach. The caller has checked that its user may grant them.
pub(crate) async fn save_bot(
    ctx: &mut Ctx,
    bot: &Id,
    grants: Permissions,
    channels: Option<&[Id]>,
) -> Result<()> {
    change(ctx.db()).await?;
    let now = ctx.now;
    let before = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT bot_grants FROM members WHERE user_id = $1 FOR UPDATE",
    )
    .bind(bot.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let before = match before {
        Some(None) => return Err(Error::invalid("A person can't become a bot.")),
        Some(Some(grants)) => store::mask(grants),
        None => Permissions::NONE,
    };
    super::roles::check_added(grants, before)?;
    sqlx::query(
        "INSERT INTO members (user_id, joined_at, bot_grants, bot_scoped) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) DO UPDATE SET bot_grants = $3, bot_scoped = $4",
    )
    .bind(bot.as_str())
    .bind(now)
    .bind(bits(grants))
    .bind(channels.is_some())
    .execute(ctx.db())
    .await?;
    sqlx::query("DELETE FROM bot_channels WHERE user_id = $1")
        .bind(bot.as_str())
        .execute(ctx.db())
        .await?;
    sqlx::query("INSERT INTO bot_channels SELECT $1, id FROM channels WHERE id = ANY($2)")
        .bind(bot.as_str())
        .bind(views::ids(channels.unwrap_or_default()))
        .execute(ctx.db())
        .await?;
    member_changed(ctx, bot);
    someone_changed(ctx, bot);
    Ok(())
}

/// Shows a bot under its name in lists and mentions.
pub(crate) async fn name_bot(ctx: &mut Ctx, bot: &Id, name: &str) -> Result<()> {
    change(ctx.db()).await?;
    sqlx::query("UPDATE members SET nickname = $2 WHERE user_id = $1 AND bot_grants IS NOT NULL")
        .bind(bot.as_str())
        .bind(name)
        .execute(ctx.db())
        .await?;
    member_changed(ctx, bot);
    Ok(())
}

/// Ends a bot's membership.
pub(crate) async fn remove_bot(ctx: &mut Ctx, bot: &Id) -> Result<()> {
    change(ctx.db()).await?;
    end_membership(ctx, bot).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mapped_groups_give_roles() {
        let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let map = BTreeMap::from([
            ("eng".to_owned(), list(&["Engineering", "Staff"])),
            ("ops".to_owned(), list(&["Staff", EVERYONE])),
        ]);
        let names = role_names(&map, &list(&["eng", "ops", "admins"]));
        assert_eq!(names, BTreeSet::from_iter(list(&["Engineering", "Staff"])));
        assert!(role_names(&BTreeMap::new(), &list(&["eng"])).is_empty());
    }
}
