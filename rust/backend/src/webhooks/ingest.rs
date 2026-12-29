//! `POST /api/webhooks/<id>/<secret>`, with the payloads and answers of 1.x.
use crate::{
    Ctx, Result, State,
    access::hold,
    bots::{answer, digest, read, refusal},
    chat::{self, Post},
    limit, stored_id,
};
use aulora_api::{Code, chat::MAX_BODY, webhooks::MAX_BODY_BYTES};
use axum::{
    body::Body,
    extract::{Path, State as Shared},
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use std::time::Duration;

/// `last_used_at` is written at most this often.
const TOUCH_MS: i64 = 60_000;
const TRIES: u32 = 4;

/// The text of a request. `content` is the field, and `text` works too, so that
/// programs that know Slack's webhooks need no change. The rest is ignored.
fn text(body: &Value) -> std::result::Result<&str, &'static str> {
    let field = |name: &str| body.get(name).and_then(Value::as_str);
    let text = field("content").or_else(|| field("text"));
    // What JavaScript trims, as in 1.x.
    let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    match text.map(|text| text.trim_matches(blank)) {
        None | Some("") => Err("invalid_payload"),
        Some(text) if text.encode_utf16().count() > MAX_BODY => Err("content_too_long"),
        Some(text) => Ok(text),
    }
}

pub(super) async fn post(
    Shared(state): Shared<State>,
    Path((id, token)): Path<(String, String)>,
    body: Body,
) -> Result<Response> {
    // It is so small that it needs no place, whoever sends it.
    let Some(sent) = read(&state, "webhooks", body, MAX_BODY_BYTES).await? else {
        return Ok(refusal(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"));
    };
    let Ok(body) = serde_json::from_slice::<Value>(&sent.bytes) else {
        return Ok(refusal(StatusCode::BAD_REQUEST, "invalid_json"));
    };
    let text = match text(&body) {
        Ok(text) => text,
        Err(name) => return Ok(refusal(StatusCode::BAD_REQUEST, name)),
    };
    let hash = digest(&token);
    let mut tries = 1;
    loop {
        match store(&state, &id, &hash, text).await {
            Err(e) if e.lost_race() && tries < TRIES => {
                let pause = rand::random_range(5..40) * u64::from(tries);
                tokio::time::sleep(Duration::from_millis(pause)).await;
                tries += 1;
            }
            result => return result,
        }
    }
}

/// Checks and posts in one transaction. A secret that is changed meanwhile
/// waits for this, or this finds it gone.
async fn store(state: &State, id: &str, hash: &[u8], text: &str) -> Result<Response> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    // Before the row. A ban holds policy alone and then stops the webhook.
    hold(ctx.db()).await?;
    // The ID has to fit as well, so a secret alone is of no use.
    let found: Option<(String, String)> = sqlx::query_as(
        "SELECT user_id, channel_id FROM webhooks
         WHERE token_hash = $1 AND id = $2 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(hash)
    .bind(id)
    .fetch_optional(ctx.db())
    .await?;
    let Some((author, channel)) = found else {
        return Ok(refusal(StatusCode::NOT_FOUND, "unknown_webhook"));
    };
    let key = format!("webhooks.post:{id}");
    match limit::take(ctx.db(), now, &key, 30, 180).await {
        Err(e) if e.code() == Code::RateLimited => {
            let mut response = refusal(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
            let wait = HeaderValue::from_static("10");
            response.headers_mut().insert(header::RETRY_AFTER, wait);
            return Ok(response);
        }
        other => other?,
    }
    let (author, channel) = (stored_id(author)?, stored_id(channel)?);
    let text = Post::Text(text.to_owned());
    let sent = match chat::post(&mut ctx, &author, &channel, text).await {
        Err(e) if matches!(e.code(), Code::Denied | Code::NotFound) => {
            return Ok(refusal(StatusCode::CONFLICT, "channel_unavailable"));
        }
        other => other?,
    };
    sqlx::query(
        "UPDATE webhooks SET last_used_at = $2 WHERE id = $1
         AND (last_used_at IS NULL OR last_used_at <= $2 - $3)",
    )
    .bind(id)
    .bind(now)
    .bind(TOUCH_MS)
    .execute(ctx.db())
    .await?;
    ctx.commit().await?;
    Ok(answer(StatusCode::OK, json!({"id": sent.id})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_payloads_of_1x_mean_the_same() {
        let long = "x".repeat(MAX_BODY + 1);
        for (body, expected) in [
            (json!({"content": " hi "}), Ok("hi")),
            (json!({"text": "slack", "channel": "#x"}), Ok("slack")),
            (json!({"content": "a", "text": "b"}), Ok("a")),
            (json!({"content": 5, "text": "b"}), Ok("b")),
            // An empty `content` isn't filled from `text`.
            (json!({"content": " ", "text": "b"}), Err("invalid_payload")),
            (json!({}), Err("invalid_payload")),
            (json!(["content"]), Err("invalid_payload")),
            (json!("content"), Err("invalid_payload")),
            (json!(null), Err("invalid_payload")),
            (json!({"content": long}), Err("content_too_long")),
        ] {
            assert_eq!(text(&body), expected);
        }
    }
}
