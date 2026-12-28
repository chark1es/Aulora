//! Owners are peers. Every one can do everything, and one always remains.
use super::{
    Scope, WORKSPACE,
    account::another_owner,
    audit, change, member_changed, someone_changed,
    store::{self, look},
};
use crate::{Ctx, Error, Handle, Result};
use aulora_api::{
    Code, Id,
    access::{Demote, Promote},
};
use serde_json::json;

const CONFIRMED_MS: i64 = 10 * 60 * 1000;

/// Refuses unless the caller signed in a moment ago. An unlocked computer must
/// not be enough to give the workspace away.
async fn confirmed(ctx: &mut Ctx) -> Result<()> {
    let session = ctx.caller()?.session.clone();
    let since = ctx.now - CONFIRMED_MS;
    sqlx::query("SELECT 1 FROM sessions WHERE id = $1 AND created_at > $2")
        .bind(session.as_str())
        .bind(since)
        .fetch_optional(ctx.db())
        .await?
        .map(|_| ())
        .ok_or_else(Error::confirm)
}

/// Locks policy and checks that the caller is an owner who is really there.
async fn as_owner(ctx: &mut Ctx) -> Result<()> {
    let (user, now) = (ctx.user()?, ctx.now);
    change(ctx.db()).await?;
    let actor = look(ctx.db(), &user, &Scope::Workspace, now).await?;
    if !actor.is_owner() {
        return Err(Error::new(Code::Denied, "Only an owner can do that."));
    }
    confirmed(ctx).await
}

async fn set(ctx: &mut Ctx, user: &Id, owner: bool) -> Result<()> {
    // An owner can't be in a timeout.
    sqlx::query(
        "UPDATE members SET owner = $2,
            timeout_until = CASE WHEN $2 THEN NULL ELSE timeout_until END WHERE user_id = $1",
    )
    .bind(user.as_str())
    .bind(owner)
    .execute(ctx.db())
    .await?;
    ctx.emit(WORKSPACE, "workspace", json!({}));
    member_changed(ctx, user);
    someone_changed(ctx, user);
    let action = if owner {
        "owner.promote"
    } else {
        "owner.demote"
    };
    audit(ctx, action, Some(user), json!({})).await
}

impl Handle for Promote {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        as_owner(ctx).await?;
        let now = ctx.now;
        let target = store::person(ctx.db(), &self.user, now).await?;
        if !target.active() {
            return Err(Error::not_found());
        }
        if target.bot.is_some() {
            return Err(Error::invalid("A bot can't be an owner."));
        }
        if target.owner {
            return Ok(());
        }
        set(ctx, &self.user, true).await
    }
}

impl Handle for Demote {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        as_owner(ctx).await?;
        // From the row itself, so that an owner whose account is blocked can
        // be demoted too.
        let owner = sqlx::query_scalar::<_, bool>("SELECT owner FROM members WHERE user_id = $1")
            .bind(self.user.as_str())
            .fetch_optional(ctx.db())
            .await?
            .ok_or_else(Error::not_found)?;
        if !owner {
            return Err(Error::conflict("They aren't an owner."));
        }
        if !another_owner(ctx.db(), &self.user).await? {
            return Err(Error::conflict("There must always be at least one owner."));
        }
        set(ctx, &self.user, false).await
    }
}
