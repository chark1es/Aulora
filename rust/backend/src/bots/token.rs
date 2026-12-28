//! A bot's API token, and the session of an hour that it gets for one.
use super::{answer, credential, digest, refusal};
use crate::{Ctx, Result, State, identity::start_for_bot, limit, stored_id};
use aulora_api::{
    Code,
    bots::{ACCESS_MS, Access},
};
use axum::{
    extract::State as Shared,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use sqlx::AssertSqlSafe;

/// Whoever changes or revokes the token waits for the `FOR SHARE`, or the
/// exchange doesn't find it any more.
const FIND: &str = "SELECT id, user_id, name FROM bots
    WHERE token_hash = $1 OR hosted_hash = $1";
type Found = (String, String, String);

/// `POST /bots/token`, with the same answers as 1.x.
pub(super) async fn exchange(Shared(state): Shared<State>, headers: HeaderMap) -> Result<Response> {
    let unknown = || Ok(refusal(StatusCode::UNAUTHORIZED, "invalid_token"));
    let Some(token) = credential(&headers, "Bot") else {
        return unknown();
    };
    let hash = digest(token);
    {
        // On a connection of its own, so that a refusal counts as well.
        let mut db = state.pool().acquire().await?;
        let found: Option<Found> = sqlx::query_as(FIND)
            .bind(&hash)
            .fetch_optional(&mut *db)
            .await?;
        let Some((id, ..)) = found else {
            return unknown();
        };
        let key = format!("bots.token:{id}");
        match limit::take(&mut db, state.now(), &key, 60, 60).await {
            Err(e) if e.code() == Code::RateLimited => {
                return Ok(refusal(StatusCode::TOO_MANY_REQUESTS, "rate_limited"));
            }
            other => other?,
        }
    }
    let mut ctx = Ctx::begin(&state, None).await?;
    // Its program runs again, somewhere else. Before the lock below, which others share.
    let back: Option<String> = sqlx::query_scalar(
        "UPDATE bots SET stands_still = false WHERE token_hash = $1 AND stands_still RETURNING id",
    )
    .bind(&hash)
    .fetch_optional(ctx.db())
    .await?;
    if let Some(bot) = back {
        super::changed(&mut ctx, &stored_id(bot)?);
    }
    let sql = format!("{FIND} FOR SHARE");
    let found: Option<Found> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(&hash)
        .fetch_optional(ctx.db())
        .await?;
    let Some((id, user, name)) = found else {
        return unknown();
    };
    let enabled =
        sqlx::query("SELECT 1 FROM users WHERE id = $1 AND disabled_at IS NULL FOR SHARE")
            .bind(&user)
            .fetch_optional(ctx.db())
            .await?;
    if enabled.is_none() {
        return Ok(refusal(StatusCode::FORBIDDEN, "bot_disabled"));
    }
    let user = stored_id(user)?;
    let (token, expires_at) = start_for_bot(&mut ctx, &user, ACCESS_MS).await?;
    ctx.commit().await?;
    let access = Access {
        token,
        expires_at,
        user_id: user,
        bot_id: stored_id(id)?,
        name,
    };
    Ok(answer(StatusCode::OK, serde_json::to_value(access)?))
}
