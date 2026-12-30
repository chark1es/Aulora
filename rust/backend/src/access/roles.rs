//! Roles, their order and who holds them.
use super::{
    Member, Permission, Permissions, Scope, WORKSPACE, audit, everyone_changed, manage, maybe,
    member_changed,
    policy::is_everyone,
    someone_changed,
    store::{self, bits, mask},
    text, views,
};
use crate::{
    Ctx, Error, Handle, Result,
    seen::{check_seen, check_text},
};
use aulora_api::{
    Code, Id,
    access::{
        ArrangeRoles, AssignRole, CreateRole, DeleteRole, EVERYONE, SetRolePermissions,
        UnassignRole, UpdateRole,
    },
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::HashSet;

const MAX_ROLES: i64 = 250;
const MAX_NAME: usize = 100;

/// Refuses bits that nobody may add: unknown ones, and retired ones, which
/// stay only where 1.x left them.
pub(super) fn check_added(next: Permissions, before: Permissions) -> Result<()> {
    let added = next.without(before);
    if !added.without(Permissions::KNOWN).is_empty() || !added.both(Permissions::RETIRED).is_empty()
    {
        return Err(Error::invalid("That permission can't be granted."));
    }
    Ok(())
}

fn too_high() -> Error {
    Error::new(Code::Denied, "That role isn't below your highest role.")
}

/// Only roles below one's own can be touched. Owners can touch them all.
pub(super) fn check_below(actor: &Member, position: i32) -> Result<()> {
    if actor.is_owner() || actor.person.rank() > i64::from(position) {
        Ok(())
    } else {
        Err(too_high())
    }
}

fn color(value: &str) -> Result<Option<String>> {
    let Some(color) = maybe(Some(value), "The color", 7, false)? else {
        return Ok(None);
    };
    let digits = color.strip_prefix('#').unwrap_or("");
    if matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Some(color.to_ascii_lowercase()));
    }
    Err(Error::invalid("Enter a color like #e07a4f."))
}

async fn find(db: &mut PgConnection, role: &Id) -> Result<(String, i32, Permissions)> {
    let (name, position, permissions) = sqlx::query_as::<_, (String, i32, i64)>(
        "SELECT name, position, permissions FROM roles WHERE id = $1",
    )
    .bind(role.as_str())
    .fetch_optional(db)
    .await?
    .ok_or_else(Error::not_found)?;
    Ok((name, position, mask(permissions)))
}

fn roles_changed(ctx: &mut Ctx) {
    ctx.emit(WORKSPACE, "roles", json!({}));
}

impl Handle for CreateRole {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let actor = manage(ctx, Permission::ManageRoles, &Scope::Workspace).await?;
        check_added(self.permissions, Permissions::NONE)?;
        actor.may_grant(self.permissions)?;
        let name = text(&self.name, "The name", MAX_NAME, false)?;
        let color = color(self.color.as_deref().unwrap_or(""))?;
        let (count, top) = sqlx::query_as::<_, (i64, i32)>(
            "SELECT count(*), coalesce(max(position), 0) FROM roles",
        )
        .fetch_one(ctx.db())
        .await?;
        if count >= MAX_ROLES {
            return Err(Error::conflict("The workspace has too many roles."));
        }
        // At one's own position it pushes one's highest role up, and so ends
        // just below it.
        let highest = if actor.is_owner() {
            top + 1
        } else {
            i32::try_from(actor.person.rank()).unwrap_or(top)
        };
        if highest < 1 {
            return Err(too_high());
        }
        let position = self.position.unwrap_or(highest).clamp(1, highest);
        sqlx::query("UPDATE roles SET position = position + 1 WHERE position >= $1 AND id <> $2")
            .bind(position)
            .bind(EVERYONE)
            .execute(ctx.db())
            .await?;
        let id = ctx.new_id();
        sqlx::query("INSERT INTO roles VALUES ($1, $2, $3, $4, $5, $6, $7)")
            .bind(id.as_str())
            .bind(&name)
            .bind(color)
            .bind(position)
            .bind(bits(self.permissions))
            .bind(self.hoisted)
            .bind(self.mentionable)
            .execute(ctx.db())
            .await?;
        roles_changed(ctx);
        let metadata = json!({"name": name, "position": position, "permissions": self.permissions});
        audit(ctx, "role.create", Some(&id), metadata).await?;
        Ok(id)
    }
}

impl Handle for UpdateRole {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage(ctx, Permission::ManageRoles, &Scope::Workspace).await?;
        let (_, position, _) = find(ctx.db(), &self.role).await?;
        check_below(&actor, position)?;
        let name = match &self.name {
            Some(name) => Some(text(name, "The name", MAX_NAME, false)?),
            None => None,
        };
        let new_color = self.color.as_deref().map(color).transpose()?;
        let (old, old_color): (String, String) =
            sqlx::query_as("SELECT name, coalesce(color, '') FROM roles WHERE id = $1")
                .bind(self.role.as_str())
                .fetch_one(ctx.db())
                .await?;
        if let Some(name) = &name {
            check_text(self.before_name.as_deref(), &old, name)?;
        }
        if let Some(color) = &new_color {
            let seen = self.before_color.as_ref();
            let seen = seen.map(|color| color.to_ascii_lowercase());
            let wanted = color.as_deref().unwrap_or_default();
            check_text(seen.as_deref(), &old_color, wanted)?;
        }
        sqlx::query(
            "UPDATE roles SET name = coalesce($2, name),
                color = CASE WHEN $3 THEN $4 ELSE color END,
                hoisted = coalesce($5, hoisted), mentionable = coalesce($6, mentionable)
             WHERE id = $1",
        )
        .bind(self.role.as_str())
        .bind(&name)
        .bind(new_color.is_some())
        .bind(new_color.clone().flatten())
        .bind(self.hoisted)
        .bind(self.mentionable)
        .execute(ctx.db())
        .await?;
        roles_changed(ctx);
        let metadata = json!({
            "name": name, "color": new_color, "hoisted": self.hoisted,
            "mentionable": self.mentionable,
        });
        audit(ctx, "role.update", Some(&self.role), metadata).await
    }
}

impl Handle for SetRolePermissions {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage(ctx, Permission::ManageRoles, &Scope::Workspace).await?;
        let (_, position, before) = find(ctx.db(), &self.role).await?;
        check_below(&actor, position)?;
        if is_everyone(&self.role) && !actor.is_owner() {
            return Err(Error::new(
                Code::Denied,
                "Only an owner can change what everyone may do.",
            ));
        }
        check_seen(self.before.as_ref(), &before, &self.permissions)?;
        check_added(self.permissions, before)?;
        // Keeping a bit isn't granting it.
        actor.may_grant(self.permissions.without(before))?;
        if self.permissions == before {
            return Ok(());
        }
        sqlx::query("UPDATE roles SET permissions = $2 WHERE id = $1")
            .bind(self.role.as_str())
            .bind(bits(self.permissions))
            .execute(ctx.db())
            .await?;
        roles_changed(ctx);
        everyone_changed(ctx);
        let metadata = json!({"from": before, "to": self.permissions});
        audit(ctx, "role.permissions", Some(&self.role), metadata).await
    }
}

impl Handle for ArrangeRoles {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage(ctx, Permission::ManageRoles, &Scope::Workspace).await?;
        if self.roles.is_empty() {
            return Err(Error::invalid("Name the roles to arrange."));
        }
        let rank = actor.person.rank();
        // In the order in which everybody sees them.
        let now: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM roles WHERE position::bigint < $1 AND id <> $2
             ORDER BY position DESC, id",
        )
        .bind(rank)
        .bind(EVERYONE)
        .fetch_all(ctx.db())
        .await?;
        let wanted = views::ids(&self.roles);
        let below: HashSet<&String> = now.iter().collect();
        let named: HashSet<&String> = wanted.iter().collect();
        if named.len() != self.roles.len() {
            return Err(Error::invalid("A role is named twice."));
        }
        if named != below {
            return Err(Error::conflict(
                "Name every role below your highest one. They may have changed in the meantime.",
            ));
        }
        let seen = self.before.as_deref().map(views::ids);
        check_seen(seen.as_ref(), &now, &wanted)?;
        // From 1 upwards. Whatever stands above moves up together if there
        // isn't room, so nobody's rank changes against it.
        let count = i64::try_from(self.roles.len()).unwrap_or(i64::MAX);
        let shift = (count + 1).saturating_sub(rank).max(0);
        if shift > 0 {
            sqlx::query(
                "UPDATE roles SET position = position + $1::bigint WHERE position::bigint >= $2",
            )
            .bind(shift)
            .bind(rank)
            .execute(ctx.db())
            .await?;
        }
        sqlx::query(
            "UPDATE roles r SET position = $2 - o.place FROM
             unnest($1::text[]) WITH ORDINALITY AS o(id, place) WHERE r.id = o.id",
        )
        .bind(views::ids(&self.roles))
        .bind(count + 1)
        .execute(ctx.db())
        .await?;
        roles_changed(ctx);
        audit(ctx, "role.reorder", None, json!({"count": count})).await
    }
}

impl Handle for DeleteRole {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage(ctx, Permission::ManageRoles, &Scope::Workspace).await?;
        let (name, position, _) = find(ctx.db(), &self.role).await?;
        if is_everyone(&self.role) {
            return Err(Error::invalid("The role of everyone can't be deleted."));
        }
        check_below(&actor, position)?;
        // Its assignments and overrides go with it.
        sqlx::query("DELETE FROM roles WHERE id = $1")
            .bind(self.role.as_str())
            .execute(ctx.db())
            .await?;
        roles_changed(ctx);
        everyone_changed(ctx);
        audit(ctx, "role.delete", Some(&self.role), json!({"name": name})).await
    }
}

/// What assigning and removing have in common. Returns the role's permissions.
async fn check_holder(ctx: &mut Ctx, user: &Id, role: &Id) -> Result<(Member, Permissions)> {
    let actor = manage(ctx, Permission::ManageRoles, &Scope::Workspace).await?;
    let now = ctx.now;
    let target = store::person(ctx.db(), user, now).await?;
    if !target.member {
        return Err(Error::not_found());
    }
    let (_, position, permissions) = find(ctx.db(), role).await?;
    if is_everyone(role) {
        return Err(Error::invalid("Everyone always holds this role."));
    }
    if target.bot.is_some() {
        return Err(Error::invalid(
            "A bot has its own permissions and no roles.",
        ));
    }
    check_below(&actor, position)?;
    // An owner needs a way to give themselves an explicit grant.
    let own = actor.is_owner() && actor.user() == user;
    if !own && !actor.person.outranks(&target) {
        return Err(Error::new(
            Code::Denied,
            "Their highest role isn't below yours.",
        ));
    }
    Ok((actor, permissions))
}

// Holding a role can also take something away, through an override that denies
// it. So assigning waits as well.
impl Handle for AssignRole {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (actor, permissions) = check_holder(ctx, &self.user, &self.role).await?;
        actor.may_grant(permissions)?;
        let done = sqlx::query("INSERT INTO member_roles VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(self.user.as_str())
            .bind(self.role.as_str())
            .execute(ctx.db())
            .await?;
        if done.rows_affected() == 0 {
            return Ok(());
        }
        member_changed(ctx, &self.user);
        someone_changed(ctx, &self.user);
        let metadata = json!({"role": self.role});
        audit(ctx, "member.role.add", Some(&self.user), metadata).await
    }
}

impl Handle for UnassignRole {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        check_holder(ctx, &self.user, &self.role).await?;
        let done = sqlx::query("DELETE FROM member_roles WHERE user_id = $1 AND role_id = $2")
            .bind(self.user.as_str())
            .bind(self.role.as_str())
            .execute(ctx.db())
            .await?;
        if done.rows_affected() == 0 {
            return Ok(());
        }
        member_changed(ctx, &self.user);
        someone_changed(ctx, &self.user);
        let metadata = json!({"role": self.role});
        audit(ctx, "member.role.remove", Some(&self.user), metadata).await
    }
}
