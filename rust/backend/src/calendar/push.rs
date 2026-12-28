//! Google's notifications. One says only that a calendar changed, so a lost,
//! repeated or late one does no harm. Servers that Google can't reach poll.
use super::{PUSHED_MS, sync};
use crate::{
    Ctx, Error, Job, Request, Result, Run, State, access,
    connections::{Access, GOOGLE_API, Trouble, channel},
    identity::{digest, secret},
    stored_id,
};
use aulora_api::{Id, access::Addon};
use axum::{
    extract::State as Shared,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use subtle::ConstantTimeEq;

/// It is part of what an operator lets through a firewall.
pub(super) const NOTIFY: &str = "/v2/calendar/notify";

const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;
const LIFE_MS: i64 = 7 * DAY_MS;

/// Google needs an HTTPS address with a public certificate. Whether it can
/// reach this one, only it knows. `GOOGLE_CALENDAR_PUSH=off` doesn't even ask.
fn reachable(state: &State) -> bool {
    state.settings().origin.starts_with("https://")
        && state.env().get("GOOGLE_CALENDAR_PUSH") != Some("off")
}

fn whole(value: &Value) -> Option<i64> {
    // The documentation shows a number, and the API sends it as text.
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

/// Sees to it that Google tells us about this calendar. A channel can't be
/// extended, so a new one starts a day before the old one ends.
pub(super) async fn ensure(
    run: &Run,
    calendar: &Id,
    connection: &Id,
    external: &str,
) -> Result<()> {
    let state = &run.state;
    if !reachable(state) {
        return Ok(());
    }
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let wanted: Option<bool> = sqlx::query_scalar(
        "SELECT c.selected AND c.watch_after <= $2 AND NOT EXISTS (
            SELECT 1 FROM calendar_channels h WHERE h.calendar_id = c.id AND h.expires_at > $3)
         FROM calendars c WHERE c.id = $1 FOR NO KEY UPDATE",
    )
    .bind(calendar.as_str())
    .bind(now)
    .bind(now + DAY_MS)
    .fetch_optional(ctx.db())
    .await?;
    if wanted != Some(true) {
        return ctx.commit().await;
    }
    let (id, token) = (ctx.new_id(), secret());
    // Stored first, because the first notification can come before the answer.
    // If the answer gets lost, another channel is asked for in an hour.
    sqlx::query(
        "INSERT INTO calendar_channels (id, connection_id, calendar_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id.as_str())
    .bind(connection.as_str())
    .bind(calendar.as_str())
    .bind(digest(&token))
    .bind(now + DAY_MS + HOUR_MS)
    .execute(ctx.db())
    .await?;
    ctx.commit().await?;

    let url = format!(
        "{GOOGLE_API}/calendar/v3/calendars/{}/events/watch",
        sync::encode(external)
    );
    let body = json!({
        "id": id, "type": "web_hook", "token": token, "expiration": now + LIFE_MS,
        "address": format!("{}{NOTIFY}", state.settings().origin),
    })
    .to_string();
    let answer = sync::google(state, connection, Access::Read, || {
        Request::post(&url, "application/json", body.clone())
    });
    let result = match answer.await {
        Ok(answer) => answer.json(),
        Err(trouble) => Err(trouble),
    };
    let mut ctx = run.begin().await?;
    match result {
        Ok(value) => {
            sqlx::query(
                "UPDATE calendar_channels SET resource_id = $2, expires_at = $3 WHERE id = $1",
            )
            .bind(id.as_str())
            .bind(value["resourceId"].as_str())
            .bind(whole(&value["expiration"]).unwrap_or(now + LIFE_MS))
            .execute(ctx.db())
            .await?;
            // The older ones wait to be stopped. For a moment both work.
            sqlx::query(
                "UPDATE calendar_channels SET calendar_id = NULL
                 WHERE calendar_id = $1 AND id <> $2",
            )
            .bind(calendar.as_str())
            .bind(id.as_str())
            .execute(ctx.db())
            .await?;
            sqlx::query("UPDATE calendars SET due_at = $2 WHERE id = $1")
                .bind(calendar.as_str())
                .bind(now + PUSHED_MS)
                .execute(ctx.db())
                .await?;
        }
        Err(Trouble::Unanswered) => {}
        Err(trouble) => {
            // Google said no, for example to the address. Polling goes on.
            let pause = match trouble {
                Trouble::Refused(_) | Trouble::Moved(_) => DAY_MS,
                _ => HOUR_MS,
            };
            sqlx::query("DELETE FROM calendar_channels WHERE id = $1")
                .bind(id.as_str())
                .execute(ctx.db())
                .await?;
            sqlx::query("UPDATE calendars SET watch_after = $2 WHERE id = $1")
                .bind(calendar.as_str())
                .bind(now + pause)
                .execute(ctx.db())
                .await?;
        }
    }
    ctx.commit().await
}

/// `POST` without a body. Everything is in the headers.
pub(super) async fn notify(Shared(state): Shared<State>, headers: HeaderMap) -> Result<StatusCode> {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let (Some(id), Some(token)) = (header("x-goog-channel-id"), header("x-goog-channel-token"))
    else {
        return Err(Error::not_found());
    };
    let row = sqlx::query_as::<_, (Option<String>, Vec<u8>, Option<String>)>(
        "SELECT calendar_id, token_hash, resource_id FROM calendar_channels
         WHERE id = $1 AND expires_at > $2",
    )
    .bind(id)
    .bind(state.now())
    .fetch_optional(state.pool())
    .await?;
    let (calendar, hash, resource) = row.ok_or_else(Error::not_found)?;
    let sent = header("x-goog-resource-id");
    let known = resource.is_none_or(|resource| sent == Some(resource.as_str()));
    if !bool::from(digest(token).ct_eq(&hash)) || !known {
        return Err(Error::not_found());
    }
    // The first message only says that the channel works.
    if header("x-goog-resource-state") == Some("sync") {
        return Ok(StatusCode::NO_CONTENT);
    }
    if let Some(calendar) = calendar {
        let mut ctx = Ctx::begin(&state, None).await?;
        let now = ctx.now;
        // Every calendar is read again once the addon is on.
        if !access::addon_on(ctx.db(), Addon::Calendar).await? {
            return Ok(StatusCode::NO_CONTENT);
        }
        sync::ask(&mut ctx, &stored_id(calendar)?, now).await?;
        ctx.commit().await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Stops one channel at Google.
#[derive(Serialize, Deserialize)]
pub(super) struct Stop {
    channel: Id,
}
impl Job for Stop {
    const KIND: &'static str = "calendar.stop";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let row = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT connection_id, resource_id FROM calendar_channels
             WHERE id = $1 AND calendar_id IS NULL",
        )
        .bind(self.channel.as_str())
        .fetch_optional(state.pool())
        .await?;
        let Some((connection, resource)) = row else {
            return Ok(());
        };
        if let Some(resource) = resource {
            let url = format!("{GOOGLE_API}/calendar/v3/channels/stop");
            let body = channel(self.channel.as_str(), &resource).to_string();
            let connection = stored_id(connection)?;
            let asked = sync::google(state, &connection, Access::Read, || {
                Request::post(&url, "application/json", body.clone())
            });
            match asked.await {
                Ok(_) => {}
                // The sweep comes back to it.
                Err(Trouble::SwitchedOff) => return Ok(()),
                Err(trouble) => trouble.for_job()?,
            }
        }
        sqlx::query("DELETE FROM calendar_channels WHERE id = $1")
            .bind(self.channel.as_str())
            .execute(state.pool())
            .await?;
        Ok(())
    }
}

pub(super) async fn sweep(ctx: &mut Ctx) -> Result<()> {
    let now = ctx.now;
    sqlx::query("DELETE FROM calendar_channels WHERE expires_at <= $1")
        .bind(now)
        .execute(ctx.db())
        .await?;
    let left: Vec<String> =
        sqlx::query_scalar("SELECT id FROM calendar_channels WHERE calendar_id IS NULL LIMIT 200")
            .fetch_all(ctx.db())
            .await?;
    for id in left {
        let job = Stop {
            channel: stored_id(id.clone())?,
        };
        ctx.enqueue(&job, Some(&id), now).await?;
    }
    Ok(())
}

/// The channels of a connection that ends, for its revocation to stop first.
pub(crate) async fn channels(db: &mut PgConnection, connection: &str) -> Result<Value> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, resource_id FROM calendar_channels
         WHERE connection_id = $1 AND resource_id IS NOT NULL ORDER BY id",
    )
    .bind(connection)
    .fetch_all(db)
    .await?;
    let list = rows.iter().map(|(id, resource)| channel(id, resource));
    Ok(Value::Array(list.collect()))
}
