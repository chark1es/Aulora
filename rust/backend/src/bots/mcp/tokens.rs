//! Tokens for AI clients, as people make and revoke them.
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    bots::{Actor, digest, hint, manage::name, managing, store},
    stored_id,
};
use aulora_api::{
    Id,
    bots::{
        CreateMcpToken, MAX_BOTS, MAX_MCP_TOKENS, MCP_DAYS, MCP_PREFIX, McpScope, McpToken,
        McpTokens, RevokeMcpToken, is_secret,
    },
};
use serde_json::json;
use std::collections::BTreeSet;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_NAME: usize = 64;

impl Handle for CreateMcpToken {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let actor = Actor::caller(ctx)?;
        // Alone, so that two of these can't pass the limit together.
        actor.changes(ctx).await?;
        let name = name(&self.name, MAX_NAME)?;
        if !MCP_DAYS.contains(&self.days) {
            return Err(Error::invalid("A token works for 7, 30, 90 or 365 days."));
        }
        if !is_secret(&self.token, MCP_PREFIX) {
            return Err(Error::invalid("That isn't a new token."));
        }
        let bots: Option<BTreeSet<Id>> = self.bots.map(|bots| bots.into_iter().collect());
        if let Some(bots) = &bots {
            if bots.is_empty() || bots.len() > MAX_BOTS {
                return Err(Error::invalid("Choose at least one bot, or all of them."));
            }
            for bot in bots {
                store::find(ctx.db(), bot).await?;
            }
        }
        let now = ctx.now;
        let hash = digest(&self.token);
        let (live, used): (i64, bool) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE expires_at > $1),
                coalesce(bool_or(token_hash = $2), false) FROM mcp_tokens",
        )
        .bind(now)
        .bind(&hash)
        .fetch_one(ctx.db())
        .await?;
        if used {
            return Err(Error::conflict("Make another token. This one is in use."));
        }
        if live >= MAX_MCP_TOKENS as i64 {
            return Err(Error::conflict(format!(
                "A workspace can have at most {MAX_MCP_TOKENS} of these tokens."
            )));
        }
        let id = ctx.new_id();
        let scope = match self.scope {
            McpScope::Read => "read",
            McpScope::Write => "write",
        };
        let chosen: Option<Vec<String>> = bots
            .as_ref()
            .map(|bots| bots.iter().map(Id::to_string).collect());
        sqlx::query(
            "INSERT INTO mcp_tokens (id, name, token_hash, token_hint, scope, bots, created_by,
                created_at, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(id.as_str())
        .bind(&name)
        .bind(hash)
        .bind(hint(&self.token))
        .bind(scope)
        .bind(chosen)
        .bind(actor.user.as_str())
        .bind(now)
        .bind(now + i64::from(self.days) * DAY_MS)
        .execute(ctx.db())
        .await?;
        let metadata = json!({
            "name": name,
            "scope": scope,
            "bots": bots.map(|bots| bots.len()),
            "days": self.days,
        });
        actor
            .note(ctx, "bot.mcp.token.create", &id, metadata)
            .await?;
        Ok(id)
    }
}

impl Handle for RevokeMcpToken {
    /// Everyone who manages bots can revoke every token.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        actor.manages(ctx).await?;
        // A tool that is running finishes first. After this, none starts.
        let name: String =
            sqlx::query_scalar("DELETE FROM mcp_tokens WHERE id = $1 RETURNING name")
                .bind(self.id.as_str())
                .fetch_optional(ctx.db())
                .await?
                .ok_or_else(Error::not_found)?;
        let metadata = json!({"name": name});
        actor
            .note(ctx, "bot.mcp.token.revoke", &self.id, metadata)
            .await
    }
}

type Row = (
    String,
    String,
    String,
    Option<Vec<String>>,
    String,
    String,
    i64,
    i64,
    Option<i64>,
);

impl Answer for McpTokens {
    /// Also those that ended since the last cleanup.
    async fn run(self, view: &mut View) -> Result<Vec<McpToken>> {
        managing(view).await?;
        sqlx::query_as::<_, Row>(
            "SELECT id, name, scope, bots, token_hint, created_by, created_at, expires_at,
                last_used_at FROM mcp_tokens ORDER BY created_at DESC, id DESC",
        )
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(
            |(id, name, scope, bots, hint, by, created_at, expires_at, last_used_at)| {
                let bots = bots.map(|bots| bots.into_iter().map(stored_id).collect::<Result<_>>());
                Ok(McpToken {
                    id: stored_id(id)?,
                    name,
                    scope: if scope == "write" {
                        McpScope::Write
                    } else {
                        McpScope::Read
                    },
                    bots: bots.transpose()?,
                    hint,
                    created_by: stored_id(by)?,
                    created_at,
                    expires_at,
                    last_used_at,
                })
            },
        )
        .collect()
    }
}
