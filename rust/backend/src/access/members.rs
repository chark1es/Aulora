//! Nicknames, timeouts, kicks and bans.
use super::{
    Member, Permission, Scope, account::end_membership, audit, manage, maybe, member_changed,
    policy::Person, someone_changed, store, views,
};
use crate::{Answer, Ctx, Error, Handle, Result, View, seen::check_text};
use aulora_api::{
    Code, Id,
    access::{
        Ban, BanUser, Bans, Explain, Explanation, Kick, MemberView, Members, MembersById, Page,
        SetNickname, TimeOut, Unban,
    },
};
use serde_json::json;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const LONGEST_MS: i64 = 3650 * DAY_MS;
const MAX_LOOKUP: usize = 300;

/// The moment a duration ends.
fn after(now: i64, duration: i64) -> Result<i64> {
    if (1..=LONGEST_MS).contains(&duration) {
        Ok(now + duration)
    } else {
        Err(Error::invalid("Choose a duration of up to ten years."))
    }
}

fn check_outranks(actor: &Member, target: &Person) -> Result<()> {
    if actor.person.outranks(target) {
        Ok(())
    } else {
        Err(Error::new(
            Code::Denied,
            "Their highest role isn't below yours.",
        ))
    }
}

/// Checks a moderator against a current member.
async fn moderate(ctx: &mut Ctx, permission: Permission, user: &Id) -> Result<()> {
    let actor = manage(ctx, permission, &Scope::Workspace).await?;
    let now = ctx.now;
    let target = store::person(ctx.db(), user, now).await?;
    if !target.member {
        return Err(Error::not_found());
    }
    check_outranks(&actor, &target)
}

impl Handle for SetNickname {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        if ctx.user()? == self.user {
            manage(ctx, Permission::ChangeOwnNickname, &Scope::Workspace).await?;
        } else {
            moderate(ctx, Permission::ManageNicknames, &self.user).await?;
        }
        let nickname = maybe(self.nickname.as_deref(), "The nickname", 80, false)?;
        let now: Option<Option<String>> =
            sqlx::query_scalar("SELECT nickname FROM members WHERE user_id = $1")
                .bind(self.user.as_str())
                .fetch_optional(ctx.db())
                .await?;
        let now = now.flatten().unwrap_or_default();
        let wanted = nickname.as_deref().unwrap_or_default();
        check_text(self.before.as_deref(), &now, wanted)?;
        sqlx::query("UPDATE members SET nickname = $2 WHERE user_id = $1")
            .bind(self.user.as_str())
            .bind(nickname)
            .execute(ctx.db())
            .await?;
        member_changed(ctx, &self.user);
        audit(ctx, "member.nickname", Some(&self.user), json!({})).await
    }
}

impl Handle for TimeOut {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        moderate(ctx, Permission::Timeout, &self.user).await?;
        let now = ctx.now;
        let until = self.duration_ms.map(|ms| after(now, ms)).transpose()?;
        sqlx::query("UPDATE members SET timeout_until = $2 WHERE user_id = $1")
            .bind(self.user.as_str())
            .bind(until)
            .execute(ctx.db())
            .await?;
        member_changed(ctx, &self.user);
        someone_changed(ctx, &self.user);
        audit(
            ctx,
            "member.timeout",
            Some(&self.user),
            json!({"until": until}),
        )
        .await
    }
}

impl Handle for Kick {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        moderate(ctx, Permission::Kick, &self.user).await?;
        end_membership(ctx, &self.user).await?;
        audit(ctx, "member.kick", Some(&self.user), json!({})).await
    }
}

impl Handle for BanUser {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage(ctx, Permission::Ban, &Scope::Workspace).await?;
        let now = ctx.now;
        // Also for someone who has left or isn't here yet, so that they can't
        // come back with another invite.
        sqlx::query("SELECT 1 FROM users WHERE id = $1")
            .bind(self.user.as_str())
            .fetch_optional(ctx.db())
            .await?
            .ok_or_else(Error::not_found)?;
        let target = store::person(ctx.db(), &self.user, now).await?;
        check_outranks(&actor, &target)?;
        let reason = maybe(self.reason.as_deref(), "The reason", 500, true)?;
        let expires_at = self.duration_ms.map(|ms| after(now, ms)).transpose()?;
        // One that has ended doesn't come back with what it kept.
        sqlx::query("DELETE FROM bans WHERE user_id = $1 AND expires_at <= $2")
            .bind(self.user.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        sqlx::query(
            "INSERT INTO bans (user_id, actor, reason, at, expires_at) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (user_id) DO UPDATE SET actor = $2, reason = $3, at = $4, expires_at = $5",
        )
        .bind(self.user.as_str())
        .bind(actor.user().as_str())
        .bind(&reason)
        .bind(now)
        .bind(expires_at)
        .execute(ctx.db())
        .await?;
        if target.member {
            end_membership(ctx, &self.user).await?;
        }
        let metadata = json!({"reason": reason, "expiresAt": expires_at});
        audit(ctx, "member.ban", Some(&self.user), metadata).await
    }
}

impl Handle for Unban {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage(ctx, Permission::Ban, &Scope::Workspace).await?;
        let now = ctx.now;
        let lifted = sqlx::query(
            "DELETE FROM bans WHERE user_id = $1 AND (expires_at IS NULL OR expires_at > $2)",
        )
        .bind(self.user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        if lifted.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        audit(ctx, "member.unban", Some(&self.user), json!({})).await
    }
}

type BanRow = (
    String,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
    bool,
);

impl Answer for Bans {
    async fn run(self, view: &mut View) -> Result<Page<Ban>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        store::allowed(view.db(), &user, Permission::Ban, &Scope::Workspace, now).await?;
        let (at, id) = views::position(self.before);
        let rows = sqlx::query_as::<_, BanRow>(
            "SELECT b.user_id, b.actor, b.reason, b.at, b.expires_at,
                u.disabled_at IS NOT NULL
                    AND NOT EXISTS (SELECT 1 FROM accounts WHERE user_id = b.user_id)
                    AND NOT EXISTS (SELECT 1 FROM bots WHERE user_id = b.user_id)
             FROM bans b JOIN users u ON u.id = b.user_id
             WHERE (b.expires_at IS NULL OR b.expires_at > $1)
             AND ($2::bigint IS NULL OR (b.at, b.user_id) < ($2, $3))
             ORDER BY b.at DESC, b.user_id DESC LIMIT $4",
        )
        .bind(now)
        .bind(at)
        .bind(id)
        .bind(views::PAGE + 1)
        .fetch_all(view.db())
        .await?;
        let bans = rows
            .into_iter()
            .map(|(user, actor, reason, at, expires_at, deleted)| {
                Ok(Ban {
                    user: crate::stored_id(user)?,
                    actor: actor.map(crate::stored_id).transpose()?,
                    reason,
                    at,
                    expires_at,
                    deleted,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(views::page(bans, |ban| (ban.at, ban.user.to_string())))
    }
}

impl Answer for Members {
    async fn run(self, view: &mut View) -> Result<Page<MemberView>> {
        views::browse(view).await?;
        let (at, id) = views::position(self.after);
        let users: Vec<String> = sqlx::query_scalar(
            "SELECT user_id FROM members WHERE $1::bigint IS NULL OR (joined_at, user_id) > ($1, $2)
             ORDER BY joined_at, user_id LIMIT $3",
        )
        .bind(at)
        .bind(id)
        .bind(views::PAGE + 1)
        .fetch_all(view.db())
        .await?;
        let members = views::members(view.db(), &users).await?;
        Ok(views::page(members, |member| {
            (member.joined_at, member.user.to_string())
        }))
    }
}

impl Answer for MembersById {
    async fn run(self, view: &mut View) -> Result<Vec<MemberView>> {
        views::browse(view).await?;
        if self.users.len() > MAX_LOOKUP {
            return Err(Error::invalid("Ask for fewer people at once."));
        }
        views::members(view.db(), &views::ids(&self.users)).await
    }
}

impl Answer for Explain {
    async fn run(self, view: &mut View) -> Result<Explanation> {
        let (caller, now) = (view.caller.user.clone(), view.now);
        // Nobody learns about a place that they can't see themselves.
        store::look(view.db(), &caller, &self.scope, now).await?;
        let user = self.user.unwrap_or_else(|| caller.clone());
        if user != caller {
            let scope = Scope::Workspace;
            store::allowed(view.db(), &caller, Permission::ManageRoles, &scope, now).await?;
        }
        store::effective(view.db(), &user, &self.scope, now).await
    }
}
