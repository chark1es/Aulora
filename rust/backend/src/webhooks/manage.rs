//! What people who manage webhooks can do with them.
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{PAGE, Permission, Scope, audit, page, position, require, visible_channels},
    bots::{belongs, digest, few, hint, name},
    seen::{check_seen, check_text},
    stored_id,
};
use aulora_api::{
    Id,
    access::{ChannelKind, Page},
    bots::{Author, is_secret},
    webhooks::{
        CreateWebhook, DeleteWebhook, MAX_NAME, MAX_PER_CHANNEL, SetWebhookToken, TOKEN_PREFIX,
        UpdateWebhook, Webhook, WebhookNames, Webhooks,
    },
};
use serde_json::json;
use std::collections::HashSet;

/// The right in this channel, and a channel that a webhook can post into.
async fn check_target(ctx: &mut Ctx, channel: &Id) -> Result<()> {
    let (user, now) = (ctx.user()?, ctx.now);
    let scope = Scope::Channel(channel.clone());
    let member = require(ctx.db(), &user, Permission::ManageWebhooks, &scope, now).await?;
    let kind = member.channel_kind();
    if !matches!(kind, Some(ChannelKind::Text | ChannelKind::Announcement)) {
        return Err(Error::invalid(
            "A webhook can only post to text and announcement channels.",
        ));
    }
    if member.is_archived() {
        return Err(Error::conflict(
            "This channel is archived. Restore it first.",
        ));
    }
    // Two of these at once must not pass the limit together.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 1750))")
        .bind(channel.as_str())
        .execute(ctx.db())
        .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM webhooks WHERE channel_id = $1 AND deleted_at IS NULL",
    )
    .bind(channel.as_str())
    .fetch_one(ctx.db())
    .await?;
    if count >= MAX_PER_CHANNEL as i64 {
        return Err(Error::conflict(format!(
            "A channel can have at most {MAX_PER_CHANNEL} webhooks."
        )));
    }
    Ok(())
}

async fn check_token(ctx: &mut Ctx, token: &str) -> Result<Vec<u8>> {
    if !is_secret(token, TOKEN_PREFIX) {
        return Err(Error::invalid("That isn't a new secret."));
    }
    let hash = digest(token);
    let used: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM webhooks WHERE token_hash = $1)")
            .bind(&hash)
            .fetch_one(ctx.db())
            .await?;
    if used {
        return Err(Error::conflict("Make another secret. This one is in use."));
    }
    Ok(hash)
}

/// The name and channel of a webhook that the caller manages. One in a channel
/// that they don't see doesn't exist for them.
async fn open(ctx: &mut Ctx, webhook: &Id) -> Result<(String, Id)> {
    let (user, now) = (ctx.user()?, ctx.now);
    let channel: String =
        sqlx::query_scalar("SELECT channel_id FROM webhooks WHERE id = $1 AND deleted_at IS NULL")
            .bind(webhook.as_str())
            .fetch_optional(ctx.db())
            .await?
            .ok_or_else(Error::not_found)?;
    let channel = stored_id(channel)?;
    let scope = Scope::Channel(channel.clone());
    require(ctx.db(), &user, Permission::ManageWebhooks, &scope, now).await?;
    // It can have been moved or deleted since the look above.
    let name: String = sqlx::query_scalar(
        "SELECT name FROM webhooks WHERE id = $1 AND channel_id = $2 AND deleted_at IS NULL
         FOR UPDATE",
    )
    .bind(webhook.as_str())
    .bind(channel.as_str())
    .fetch_optional(ctx.db())
    .await?
    .ok_or_else(Error::not_found)?;
    Ok((name, channel))
}

/// Whether whoever made its secret sees this channel. Somebody else decides where it posts, so
/// that alone stops nothing.
async fn knows(ctx: &mut Ctx, webhook: &Id, channel: &Id) -> Result<Option<bool>> {
    let by: Option<String> = sqlx::query_scalar("SELECT token_by FROM webhooks WHERE id = $1")
        .bind(webhook.as_str())
        .fetch_one(ctx.db())
        .await?;
    let Some(by) = by else {
        return Ok(None);
    };
    let (by, now) = (stored_id(by)?, ctx.now);
    let seen = visible_channels(ctx.db(), &by, now).await?;
    Ok(Some(seen.iter().any(|(id, _)| id == channel)))
}

impl Handle for CreateWebhook {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        check_target(ctx, &self.channel).await?;
        let name = name(&self.name, MAX_NAME)?;
        let hash = check_token(ctx, &self.token).await?;
        let (user, id, now) = (ctx.user()?, ctx.new_id(), ctx.now);
        // The form of 1.x, by which clients know a webhook's messages.
        let author = stored_id(format!("webhook_{id}"))?;
        sqlx::query("INSERT INTO users (id, created_at, disabled_at) VALUES ($1, $2, $2)")
            .bind(author.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        sqlx::query(
            "INSERT INTO webhooks (id, user_id, channel_id, name, token_hash, token_hint,
                created_by, created_at, token_by, token_sees)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $7, true)",
        )
        .bind(id.as_str())
        .bind(author.as_str())
        .bind(self.channel.as_str())
        .bind(&name)
        .bind(hash)
        .bind(hint(&self.token))
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        let metadata = json!({"name": name, "channel": self.channel});
        audit(ctx, "webhook.create", Some(&id), metadata).await?;
        Ok(id)
    }
}

impl Handle for UpdateWebhook {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        // Locked, so what the caller saw can be compared.
        let (old, from) = open(ctx, &self.webhook).await?;
        let mut changed = Vec::new();
        let mut next = old.clone();
        if let Some(wanted) = &self.name {
            next = name(wanted, MAX_NAME)?;
            check_text(self.before_name.as_deref(), &old, &next)?;
            if next != old {
                changed.push("name");
            }
        }
        let mut channel = from.clone();
        if let Some(to) = &self.channel {
            check_seen(self.before_channel.as_ref(), &from, to)?;
        }
        if let Some(to) = self.channel.filter(|to| *to != from) {
            check_target(ctx, &to).await?;
            channel = to;
            changed.push("channel");
        }
        if changed.is_empty() {
            return Ok(());
        }
        let sees = knows(ctx, &self.webhook, &channel).await?;
        sqlx::query(
            "UPDATE webhooks SET name = $2, channel_id = $3, token_sees = $4 WHERE id = $1",
        )
        .bind(self.webhook.as_str())
        .bind(next)
        .bind(channel.as_str())
        .bind(sees)
        .execute(ctx.db())
        .await?;
        let metadata = json!({"changed": changed, "from": from, "to": channel});
        audit(ctx, "webhook.update", Some(&self.webhook), metadata).await
    }
}

impl Handle for SetWebhookToken {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        open(ctx, &self.webhook).await?;
        let hash = check_token(ctx, &self.token).await?;
        let user = ctx.user()?;
        sqlx::query(
            "UPDATE webhooks SET token_hash = $2, token_hint = $3, token_by = $4,
                token_sees = true, token_lost_at = NULL WHERE id = $1",
        )
        .bind(self.webhook.as_str())
        .bind(hash)
        .bind(hint(&self.token))
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        audit(ctx, "webhook.token.rotate", Some(&self.webhook), json!({})).await
    }
}

impl Handle for DeleteWebhook {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (name, _) = open(ctx, &self.webhook).await?;
        let now = ctx.now;
        sqlx::query(
            "UPDATE webhooks SET deleted_at = $2, token_hash = NULL, token_hint = NULL
             WHERE id = $1",
        )
        .bind(self.webhook.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        let metadata = json!({"name": name});
        audit(ctx, "webhook.delete", Some(&self.webhook), metadata).await
    }
}

type Row = (
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    i64,
    Option<i64>,
    bool,
);

impl Answer for Webhooks {
    async fn run(self, view: &mut View) -> Result<Page<Webhook>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let mine: HashSet<Id> = visible_channels(view.db(), &user, now)
            .await?
            .into_iter()
            .filter(|(_, permissions)| permissions.has(Permission::ManageWebhooks))
            .map(|(channel, _)| channel)
            .collect();
        if mine.is_empty() {
            return Err(Error::denied());
        }
        let mine: Vec<String> = mine.into_iter().map(String::from).collect();
        let (at, id) = position(self.before);
        let webhooks = sqlx::query_as::<_, Row>(
            "SELECT id, user_id, channel_id, name, token_hint, created_by, created_at,
                last_used_at, token_lost_at IS NOT NULL
             FROM webhooks WHERE deleted_at IS NULL AND channel_id = ANY($1)
                AND ($2::bigint IS NULL OR (created_at, id) < ($2, $3))
             ORDER BY created_at DESC, id DESC LIMIT $4",
        )
        .bind(mine)
        .bind(at)
        .bind(id)
        .bind(PAGE + 1)
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(
            |(id, user, channel, name, token_hint, by, created_at, last_used_at, lost)| {
                Ok(Webhook {
                    id: stored_id(id)?,
                    user: stored_id(user)?,
                    channel: stored_id(channel)?,
                    name,
                    token_hint,
                    created_by: stored_id(by)?,
                    created_at,
                    last_used_at,
                    lost,
                })
            },
        )
        .collect::<Result<Vec<_>>>()?;
        Ok(page(webhooks, |one| (one.created_at, one.id.to_string())))
    }
}

impl Answer for WebhookNames {
    async fn run(self, view: &mut View) -> Result<Vec<Author>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        belongs(view.db(), &user, now).await?;
        few(&self.users)?;
        // A name can tell what a private channel is about.
        let seen = visible_channels(view.db(), &user, now).await?;
        let seen: Vec<String> = seen.into_iter().map(|(id, _)| id.into()).collect();
        sqlx::query_as::<_, (String, String)>(
            "SELECT user_id, name FROM webhooks WHERE user_id = ANY($1) AND channel_id = ANY($2)",
        )
        .bind(self.users.iter().map(Id::as_str).collect::<Vec<_>>())
        .bind(seen)
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(|(user, name)| {
            Ok(Author {
                user: stored_id(user)?,
                name,
            })
        })
        .collect()
    }
}
