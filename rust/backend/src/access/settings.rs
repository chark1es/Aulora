//! The workspace's name, policies and switches.
use super::{Permission, Scope, WORKSPACE, audit, everyone_changed, manage, maybe, store, text};
use crate::{
    Answer, Ctx, Error, Handle, Result, View, connections,
    seen::{check_list, check_text},
};
use aulora_api::{
    Code, Id,
    access::{Addon, GetSettings, SetAddon, Settings, UpdateSettings, UpdateWorkspace},
    identity::Welcome,
};
use serde_json::{Value, json};
use sqlx::PgConnection;

const MAX_DOMAINS: usize = 100;
const MAX_AUDIT_DAYS: u32 = 3650;
/// What a new workspace starts with, as in 1.x.
pub(super) const AUDIT_DAYS: u32 = 180;

pub(super) async fn claimed(db: &mut PgConnection) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT claimed_at IS NOT NULL FROM workspace")
            .fetch_one(db)
            .await?,
    )
}

pub(crate) async fn load(db: &mut PgConnection) -> Result<Settings> {
    let value: Value = sqlx::query_scalar("SELECT settings FROM workspace")
        .fetch_one(db)
        .await?;
    Ok(serde_json::from_value(value)?)
}

/// What the workspace shows to people who haven't signed in.
pub(crate) struct Front {
    pub name: String,
    pub description: String,
    pub icon_seed: String,
    pub signup: bool,
    pub invite_only: bool,
}

/// For 1.x clients, which show it next to the request to update.
pub(crate) async fn for_legacy(db: &mut PgConnection) -> Result<Front> {
    let (name, description, icon_seed) = sqlx::query_as::<_, (String, String, String)>(
        "SELECT name, description, icon_seed FROM workspace",
    )
    .fetch_one(&mut *db)
    .await?;
    let settings = load(db).await?;
    Ok(Front {
        name,
        description,
        icon_seed,
        signup: settings.signup_enabled,
        invite_only: settings.invite_only,
    })
}

/// For the page for signing in.
pub(crate) async fn welcome(db: &mut PgConnection) -> Result<Welcome> {
    let (name, description, icon_seed, logo) = sqlx::query_as::<_, (String, String, String, bool)>(
        "SELECT name, description, icon_seed, logo IS NOT NULL FROM workspace",
    )
    .fetch_one(db)
    .await?;
    Ok(Welcome {
        name,
        description,
        icon_seed,
        logo,
    })
}

pub(super) async fn save(db: &mut PgConnection, settings: &Settings) -> Result<()> {
    sqlx::query("UPDATE workspace SET settings = $1")
        .bind(serde_json::to_value(settings)?)
        .execute(db)
        .await?;
    Ok(())
}

/// Whether the addon is on, for work that waits meanwhile instead of failing.
pub(crate) async fn addon_on(db: &mut PgConnection, addon: Addon) -> Result<bool> {
    Ok(load(db).await?.addons.contains(&addon))
}

pub(crate) fn switched_off() -> Error {
    Error::new(
        Code::Denied,
        "This is turned off for the workspace. Someone who manages the workspace can turn it on.",
    )
}

/// Refuses while the operator has the addon switched off. Roles are a separate
/// question.
pub(crate) async fn require_addon(db: &mut PgConnection, addon: Addon) -> Result<()> {
    if addon_on(db, addon).await? {
        Ok(())
    } else {
        Err(switched_off())
    }
}

impl Handle for UpdateWorkspace {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage(ctx, Permission::ManageWorkspace, &Scope::Workspace).await?;
        let (old, old_description): (String, String) =
            sqlx::query_as("SELECT name, description FROM workspace")
                .fetch_one(ctx.db())
                .await?;
        let mut changed = Vec::new();
        if let Some(name) = &self.name {
            let name = text(name, "The name", 80, false)?;
            check_text(self.before_name.as_deref(), &old, &name)?;
            sqlx::query("UPDATE workspace SET name = $1")
                .bind(name)
                .execute(ctx.db())
                .await?;
            changed.push("name");
        }
        if let Some(description) = &self.description {
            let description = maybe(Some(description), "The description", 1000, true)?;
            let description = description.unwrap_or_default();
            let seen = self.before_description.as_deref();
            check_text(seen, &old_description, &description)?;
            sqlx::query("UPDATE workspace SET description = $1")
                .bind(description)
                .execute(ctx.db())
                .await?;
            changed.push("description");
        }
        if let Some(seed) = &self.icon_seed {
            let seed = text(seed, "The icon", 200, false)?;
            sqlx::query("UPDATE workspace SET icon_seed = $1")
                .bind(seed)
                .execute(ctx.db())
                .await?;
            changed.push("iconSeed");
        }
        if changed.is_empty() {
            return Ok(());
        }
        ctx.emit(WORKSPACE, "workspace", json!({}));
        audit(
            ctx,
            "server.updateBranding",
            None,
            json!({"changed": changed}),
        )
        .await
    }
}

/// Sets or removes the logo. The attachments package calls this after it has
/// checked that the file is an image and belongs to the caller.
#[allow(dead_code)]
pub(crate) async fn set_logo(ctx: &mut Ctx, file: Option<&Id>) -> Result<()> {
    manage(ctx, Permission::ManageWorkspace, &Scope::Workspace).await?;
    sqlx::query("UPDATE workspace SET logo = $1")
        .bind(file.map(Id::as_str))
        .execute(ctx.db())
        .await?;
    ctx.emit(WORKSPACE, "workspace", json!({}));
    audit(ctx, "server.setLogo", None, json!({"set": file.is_some()})).await
}

fn domain(value: &str) -> Result<String> {
    let value = value.trim().trim_start_matches('@').to_lowercase();
    let valid = value.contains('.')
        && value.len() <= 253
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains(|c: char| c.is_whitespace() || c.is_control() || c == '@');
    if valid {
        Ok(value)
    } else {
        Err(Error::invalid("Enter domains like example.com."))
    }
}

impl Handle for UpdateSettings {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage(ctx, Permission::ManageWorkspace, &Scope::Workspace).await?;
        let before = load(ctx.db()).await?;
        let mut next = before.clone();
        let set = |field: &mut bool, value: Option<bool>| *field = value.unwrap_or(*field);
        set(&mut next.signup_enabled, self.signup_enabled);
        set(&mut next.invite_only, self.invite_only);
        set(&mut next.voice_enabled, self.voice_enabled);
        set(&mut next.video_enabled, self.video_enabled);
        set(&mut next.screen_share_enabled, self.screen_share_enabled);
        set(&mut next.pip_video_enabled, self.pip_video_enabled);
        set(
            &mut next.video_reduction_enabled,
            self.video_reduction_enabled,
        );
        if let Some(domains) = &self.allowed_email_domains {
            if domains.len() > MAX_DOMAINS {
                return Err(Error::invalid("That's too many domains."));
            }
            let mut domains = domains
                .iter()
                .map(|value| domain(value))
                .collect::<Result<Vec<_>>>()?;
            domains.sort();
            domains.dedup();
            let seen = self.before_email_domains.as_deref();
            check_list(seen, &before.allowed_email_domains, &domains)?;
            next.allowed_email_domains = domains;
        }
        if let Some(count) = self.max_call_participants {
            next.max_call_participants = count.clamp(2, 50);
        }
        if let Some(days) = self.audit_days {
            // Otherwise a manager could shorten the log to hide something.
            if !actor.is_owner() {
                return Err(Error::new(
                    Code::Denied,
                    "Only an owner can change how long the audit log is kept.",
                ));
            }
            next.audit_days = Some(days.min(MAX_AUDIT_DAYS));
        }
        if next == before {
            return Ok(());
        }
        save(ctx.db(), &next).await?;
        ctx.emit(WORKSPACE, "workspace", json!({}));
        let calls = |s: &Settings| (s.voice_enabled, s.video_enabled, s.screen_share_enabled);
        if calls(&next) != calls(&before) {
            ctx.access_changed(None);
        }
        let changed = changes(&serde_json::to_value(before)?, &serde_json::to_value(next)?);
        audit(ctx, "server.updateSettings", None, changed).await
    }
}

/// The fields that differ, each with its old and new value.
fn changes(before: &Value, after: &Value) -> Value {
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return json!({});
    };
    after
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value))
        .map(|(key, value)| (key.clone(), json!({"from": before.get(key), "to": value})))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

impl Handle for SetAddon {
    // Switching off closes the feature for everyone who has it open.
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage(ctx, Permission::ManageWorkspace, &Scope::Workspace).await?;
        let mut settings = load(ctx.db()).await?;
        let changed = if self.enabled {
            settings.addons.insert(self.addon)
        } else {
            settings.addons.remove(&self.addon)
        };
        if !changed {
            return Ok(());
        }
        save(ctx.db(), &settings).await?;
        if self.enabled {
            connections::switched_on(ctx, self.addon).await?;
        }
        ctx.emit(WORKSPACE, "workspace", json!({}));
        // The state of each section is part of a member's own access.
        everyone_changed(ctx);
        let metadata = json!({"addon": self.addon, "enabled": self.enabled});
        audit(ctx, "addons.setEnabled", None, metadata).await
    }
}

impl Answer for GetSettings {
    async fn run(self, view: &mut View) -> Result<Settings> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let scope = Scope::Workspace;
        store::allowed(view.db(), &user, Permission::ManageWorkspace, &scope, now).await?;
        load(view.db()).await
    }
}
