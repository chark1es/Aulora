//! Bots: accounts that a program acts through. The README beside this file has
//! the rules, and what each answer about hosting would mean.
mod bridge;
mod events;
mod holders;
mod hosting;
mod import;
mod manage;
mod mcp;
mod reach;
mod source;
mod store;
mod token;

#[cfg(test)]
pub(crate) use events::poll;
pub(crate) use holders::{held_by, holders_of, let_in, shared, waiting};
pub(crate) use import::token as imported_token;
pub(crate) use manage::name;

use crate::{
    Cleanup, Ctx, Error, Event, Job, Module, Result, Run, State, Stream, View,
    access::{Member, Permission, Scope, allowed, audit_as, change, effective, require},
    seats::{Broken, Sent, Who, collect},
    webhooks,
};
use aulora_api::{
    Id,
    bots::{self as api, BotChange, BotsSnapshot},
    people::MAX_LOOKUP,
};
use aulora_crypto::scope;
use axum::{
    Json, Router,
    body::Body,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use holders::Why;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::time::Duration;

const STREAM: &str = "bots";

pub fn module() -> Module {
    let routes = Router::new()
        .route(api::path::TOKEN, post(token::exchange))
        .route(api::path::EVENTS, post(events::ask))
        .route(
            &format!("{}/api/{{kind}}", api::path::BRIDGE),
            post(bridge::call),
        )
        .route("/bots/runner/desired", get(hosting::desired))
        .route("/bots/runner/bundle", get(hosting::bundle))
        .route("/bots/runner/credential", post(hosting::credential))
        .route("/bots/runner/report", post(hosting::report))
        .route("/bots/runner/logs", post(hosting::logs))
        .route(
            api::path::MCP,
            post(mcp::call).get(mcp::refuse).delete(mcp::refuse),
        );
    Module::new()
        .migration(1700, "bots", include_str!("../../migrations/1700_bots.sql"))
        .migration(
            1701,
            "bots of 1.x",
            include_str!("../../migrations/1701_bots_of_1x.sql"),
        )
        .migration(
            1702,
            "bot holders",
            include_str!("../../migrations/1702_bot_holders.sql"),
        )
        .migration(
            1703,
            "bot reach",
            include_str!("../../migrations/1703_bot_reach.sql"),
        )
        .migration(
            1704,
            "bot rights",
            include_str!("../../migrations/1704_bot_rights.sql"),
        )
        .migration(
            1705,
            "bots at the door",
            include_str!("../../migrations/1705_bots_at_the_door.sql"),
        )
        .sealed("bot_files", "content", scope::BOT_FILE, "bot_id")
        .sealed("bot_revisions", "env", scope::BOT_ENV, "bot_id")
        .sealed("bot_logs", "line", scope::BOT_LOG, "bot_id")
        .sealed("bot_events", "emoji", scope::REACTION, "message_id")
        .stream::<Bots>()
        .job::<Prune>()
        .job::<reach::Farewells>()
        .cleanup::<Personal>()
        .message_hook::<events::Watch>()
        .command::<api::CreateBot>()
        .command::<api::UpdateBot>()
        .command::<api::SwitchBot>()
        .command::<api::SetGrants>()
        .command::<api::SaveFiles>()
        .command::<api::SetEnv>()
        .command::<api::Deploy>()
        .command::<api::TakeOver>()
        .command::<api::Undeploy>()
        .command::<api::RestartBot>()
        .command::<api::SetToken>()
        .command::<api::RevokeToken>()
        .command::<api::DeleteBot>()
        .command::<api::CreateMcpToken>()
        .command::<api::RevokeMcpToken>()
        .query::<api::Bots>()
        .query::<api::GetGrants>()
        .query::<api::Revisions>()
        .query::<api::GetSource>()
        .query::<api::Logs>()
        .query::<api::GetRunner>()
        .query::<api::McpTokens>()
        .query::<api::BotNames>()
        .import::<import::Bots>()
        .import::<import::Files>()
        .import::<import::Logs>()
        .import::<import::Tokens>()
        .routes(routes)
}

/// Who changes a bot: someone who is signed in, or an AI client with a token of
/// theirs. Both are held to that person's rights at this moment.
struct Actor {
    user: Id,
    mcp: Option<Id>,
}

impl Actor {
    fn caller(ctx: &Ctx) -> Result<Self> {
        Ok(Self {
            user: ctx.user()?,
            mcp: None,
        })
    }

    /// For what changes a bot and not who may do what.
    async fn manages(&self, ctx: &mut Ctx) -> Result<Member> {
        let now = ctx.now;
        let scope = Scope::Workspace;
        require(ctx.db(), &self.user, Permission::ManageBots, &scope, now).await
    }

    /// For what changes a bot's membership or account.
    async fn changes(&self, ctx: &mut Ctx) -> Result<Member> {
        let now = ctx.now;
        change(ctx.db()).await?;
        let scope = Scope::Workspace;
        allowed(ctx.db(), &self.user, Permission::ManageBots, &scope, now).await
    }

    /// Never put code, values or tokens in the metadata.
    async fn note(&self, ctx: &mut Ctx, action: &str, on: &Id, mut metadata: Value) -> Result<()> {
        if let Some(token) = &self.mcp {
            metadata["via"] = "mcp".into();
            metadata["token"] = token.as_str().into();
        }
        audit_as(ctx, Some(&self.user), action, Some(on), metadata).await
    }
}

/// A question that only people who manage bots may ask.
async fn managing(view: &mut View) -> Result<()> {
    let (user, now) = (view.caller.user.clone(), view.now);
    let scope = Scope::Workspace;
    allowed(view.db(), &user, Permission::ManageBots, &scope, now).await?;
    Ok(())
}

/// A question that every member may ask, with or without any right.
pub(crate) async fn belongs(db: &mut PgConnection, user: &Id, now: i64) -> Result<()> {
    let person = effective(db, user, &Scope::Workspace, now).await?;
    if person.member && !person.banned {
        Ok(())
    } else {
        Err(Error::denied())
    }
}

/// Refuses to look for the names of too many at once.
pub(crate) fn few(users: &[Id]) -> Result<()> {
    if users.len() > MAX_LOOKUP {
        return Err(Error::invalid("Ask for fewer names at once."));
    }
    Ok(())
}

fn changed(ctx: &mut Ctx, bot: &Id) {
    ctx.emit(STREAM, "bot", json!({"id": bot}));
}

/// A new channel doesn't change what anybody has, but a bot can read it at once.
pub(crate) async fn channel_made(ctx: &mut Ctx) -> Result<()> {
    holders::look_again(ctx, Why::Made(None)).await
}

/// The same for a category, which a bot with `ManageChannels` can change at once.
pub(crate) async fn category_made(ctx: &mut Ctx, category: &Id) -> Result<()> {
    holders::look_again(ctx, Why::Made(Some(category))).await
}

/// How many programs ran on the old server and nowhere since the move, without the bots
/// that somebody has switched off.
pub(crate) async fn standing_still(db: &mut PgConnection) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM bots b JOIN users u ON u.id = b.user_id
         WHERE b.stands_still AND b.deleted_at IS NULL AND u.disabled_at IS NULL",
    )
    .fetch_one(db)
    .await?)
}

/// Whether this server runs bots.
pub(crate) fn hosts(state: &crate::State) -> bool {
    hosting::switch(state).is_some()
}

/// Every token here has 256 random bits, so a plain digest gives nothing away.
/// It is the digest of 1.x, and tokens from there go on working.
pub(crate) fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// A secret that this server makes, for a program that it starts itself.
fn secret(prefix: &str) -> String {
    let random = rand::random::<[u8; 32]>();
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(random))
}

/// The last four characters, which tell tokens apart.
pub(crate) fn hint(token: &str) -> &str {
    token.get(token.len().saturating_sub(4)..).unwrap_or("")
}

/// The credential behind a scheme such as `Bearer`.
fn credential<'a>(headers: &'a HeaderMap, scheme: &str) -> Option<&'a str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (given, rest) = value.split_once(' ')?;
    let rest = rest.trim();
    (given.eq_ignore_ascii_case(scheme) && !rest.is_empty()).then_some(rest)
}

/// An answer that no cache may keep.
pub(crate) fn answer(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `{"error": "<name>"}`, as the programs of 1.x expect it.
pub(crate) fn refusal(status: StatusCode, name: &str) -> Response {
    answer(status, json!({"error": name}))
}

/// The whole body, or `None` if it is longer than that or broke off. Hold on to it until
/// everything is done, because its place goes with it. `who` is a name for the sender.
///
/// # Errors
///
/// There was no place for it.
pub(crate) async fn read(state: &State, who: &str, body: Body, max: usize) -> Result<Option<Sent>> {
    match collect(body, max, state.bodies(), Who::One(who)).await {
        Ok(sent) => Ok(Some(sent)),
        Err(Broken::Busy) => Err(Error::busy()),
        Err(Broken::TooLarge | Broken::Gone) => Ok(None),
    }
}

/// The list of bots, live, for those who manage them.
struct Bots;
impl Stream for Bots {
    const PREFIX: &'static str = STREAM;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        managing(view).await
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        Ok(serde_json::to_value(BotsSnapshot {
            bots: store::list(view.db(), &user, now).await?,
            runner: hosting::runner(&state, view.db()).await?,
        })?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let bots = store::list(view.db(), &user, now).await?;
        events
            .iter()
            .enumerate()
            .map(|(at, event)| {
                let later = &events[at + 1..];
                if later.iter().any(|later| later.data == event.data) {
                    return Ok(None);
                }
                let Some(id) = event.data["id"].as_str().and_then(Id::new) else {
                    return Ok(None);
                };
                let bot = bots.iter().find(|bot| bot.id == id).cloned();
                Ok(Some(serde_json::to_value(BotChange { id, bot })?))
            })
            .collect()
    }
}

/// An account that is deleted leaves its bots to the workspace, and takes the
/// tokens with it that work in its name.
struct Personal;
impl Cleanup for Personal {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        sqlx::query("DELETE FROM mcp_tokens WHERE created_by = $1")
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
        Ok(())
    }

    async fn left(ctx: &mut Ctx, user: &Id) -> Result<()> {
        holders::left(ctx, user).await
    }

    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        holders::look_again(ctx, Why::Changed(user)).await
    }
}

/// Forgets events that are too old to ask for, and tokens that have ended.
#[derive(Serialize, Deserialize)]
struct Prune {}

impl Job for Prune {
    const KIND: &'static str = "bots.prune";
    const EVERY: Option<Duration> = Some(Duration::from_secs(10 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        sqlx::query("DELETE FROM mcp_tokens WHERE expires_at <= $1")
            .bind(run.state.now())
            .execute(run.state.pool())
            .await?;
        // What an update or a move from 1.x brought along. Somebody who left long ago can have
        // it still.
        let unseen: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM bot_holders
                    WHERE (beyond IS NULL OR NOT looked) AND lost_at IS NULL)
                OR EXISTS (SELECT 1 FROM webhooks WHERE token_hash IS NOT NULL
                    AND token_by IS NOT NULL AND token_sees IS NULL)",
        )
        .fetch_one(run.state.pool())
        .await?;
        if unseen {
            let mut ctx = run.begin().await?;
            change(ctx.db()).await?;
            holders::look_again(&mut ctx, Why::Unseen).await?;
            webhooks::look_again(&mut ctx, None, true).await?;
            ctx.commit().await?;
        }
        events::prune(run).await
    }
}
