//! Access tokens for whoever may use them, refreshed by one worker at a time,
//! and requests that carry them.
use super::{
    GRANT, MINUTE_MS, addon, changed, forget, open, personal,
    provider::{self, Config, Refused, Tokens},
    revoke, seal, seams, service_name,
};
use crate::{Ctx, Error, Reply, Request, Result, State, access, new_id, stored_id};
use aulora_api::{
    Code, Failure, Id,
    connections::{Access, Service},
};
use axum::http::HeaderMap;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::time::Duration;

/// A token that ends sooner than this is refreshed first.
const MARGIN_MS: i64 = 2 * MINUTE_MS;
/// Longer than a token request can take.
const LEASE_MS: i64 = 30 * 1000;
/// How long to wait for another worker's refresh.
const PATIENCE: Duration = Duration::from_secs(12);
/// The longest pause that a service can ask for.
const MAX_REST_MS: i64 = 24 * 60 * MINUTE_MS;

/// Whose access to use.
#[derive(Clone, Copy)]
pub(crate) enum Whose<'a> {
    Person(&'a Id, Service),
    /// A connection by its ID, for work that was started with it.
    Connection(&'a Id),
}

/// A valid access token. It has no `Debug`, so that nothing prints it.
pub(crate) struct Token {
    pub value: String,
    pub connection: Id,
    /// The service's ID of the account.
    pub account: String,
    service: Service,
    /// The grant that it came from, as stored. A refusal of this token says nothing about another.
    sealed: String,
}

/// Why there is no token or no answer.
#[derive(Debug)]
pub(crate) enum Trouble {
    /// The operator hasn't set the service up.
    NotConfigured,
    /// The addon is off for the workspace. The grant stays, and nobody uses it.
    SwitchedOff,
    /// The person isn't in the workspace now.
    NotMember,
    NotConnected,
    /// The grant is gone. Only the person can change that.
    Lost,
    /// The person allowed reading only.
    NeedsAccess,
    /// The service asked for a pause of this many milliseconds.
    Resting(i64),
    /// No token right now. Nothing was sent.
    Unavailable,
    /// It was sent, and nobody knows whether it was done.
    Unanswered,
    /// The service said no, with this status.
    Refused(u16),
    /// It is at this address now. Nothing was done.
    Moved(String),
    Internal(Error),
}

impl From<Error> for Trouble {
    fn from(e: Error) -> Self {
        Self::Internal(e)
    }
}
impl From<sqlx::Error> for Trouble {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<Trouble> for Error {
    fn from(trouble: Trouble) -> Self {
        let denied = |message: &str| Self::new(Code::Denied, message);
        match trouble {
            Trouble::NotConfigured => denied("This server isn't set up for that service."),
            Trouble::SwitchedOff => access::switched_off(),
            Trouble::NotMember => denied("You're not a member of this workspace."),
            Trouble::NotConnected => denied("Connect your account first."),
            Trouble::Lost => denied("The connection has ended. Connect your account again."),
            Trouble::NeedsAccess => denied("Allow Aulora to make changes first."),
            Trouble::Resting(ms) => {
                let failure = Failure {
                    code: Code::RateLimited,
                    message: "The service wants a pause. Try again later.".into(),
                    retry_after_ms: Some(ms.max(0).unsigned_abs()),
                };
                Self::Failure(failure.into())
            }
            Trouble::Unavailable | Trouble::Unanswered => Self::new(
                Code::Unavailable,
                "The service doesn't answer. Try again later.",
            ),
            Trouble::Refused(403) => {
                denied("The service refuses this. Your account or Aulora has no permission there.")
            }
            Trouble::Refused(404 | 410) | Trouble::Moved(_) => Self::new(
                Code::NotFound,
                "That doesn't exist there, or your account can't see it.",
            ),
            Trouble::Refused(409 | 412) => Self::conflict("It has changed there meanwhile."),
            Trouble::Refused(_) => Self::invalid("The service doesn't accept this."),
            Trouble::Internal(e) => e,
        }
    }
}

impl Trouble {
    /// For a job that only follows a connection. If the person has to act or the
    /// service has said no, trying again helps nobody, and the job is over. While
    /// the addon is off it is over as well, and the sweeps start it again after that.
    pub(crate) fn for_job(self) -> Result<()> {
        match self {
            Self::NotConfigured
            | Self::SwitchedOff
            | Self::NotMember
            | Self::NotConnected
            | Self::Lost
            | Self::NeedsAccess
            | Self::Refused(_)
            | Self::Moved(_) => Ok(()),
            other => Err(other.into()),
        }
    }
}

type Row = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Vec<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

/// A row that has a grant.
struct Held {
    id: Id,
    user: Id,
    service: Service,
    client: String,
    account: String,
    scopes: Vec<String>,
    /// As stored, to notice when someone else replaced them.
    sealed: String,
    expires_at: Option<i64>,
    resting_until: Option<i64>,
}

async fn held(state: &State, whose: Whose<'_>) -> Result<Held, Trouble> {
    let (connection, user, service) = match whose {
        Whose::Connection(id) => (Some(id.as_str()), None, None),
        Whose::Person(user, service) => (None, Some(user.as_str()), Some(service_name(service))),
    };
    let row = sqlx::query_as::<_, Row>(
        "SELECT id, user_id, service, client_id, account_id, scopes, tokens, token_expires_at,
            resting_until FROM connections WHERE id = $1 OR (user_id = $2 AND service = $3)",
    )
    .bind(connection)
    .bind(user)
    .bind(service)
    .fetch_optional(state.pool())
    .await?;
    let Some((id, user, service, client, account, scopes, tokens, expires_at, resting_until)) = row
    else {
        return Err(Trouble::NotConnected);
    };
    let (Some(client), Some(account), Some(sealed)) = (client, account, tokens) else {
        return Err(Trouble::Lost);
    };
    Ok(Held {
        id: stored_id(id)?,
        user: stored_id(user)?,
        service: provider::service(&service)?,
        client,
        account,
        scopes,
        sealed,
        expires_at,
        resting_until,
    })
}

/// An access token that works now for this person or connection, or the reason
/// why there is none. `rejected` is one that the service has just refused, so
/// the same one doesn't come back.
///
/// It refreshes once at most. Whatever the service gives then is all that there is, and asking
/// again would only go round.
///
/// It asks the network, so never call it in a transaction.
pub(crate) async fn token(
    state: &State,
    whose: Whose<'_>,
    needs: Access,
    rejected: Option<&str>,
) -> Result<Token, Trouble> {
    let until = tokio::time::Instant::now() + PATIENCE;
    let mut renewed = false;
    loop {
        let now = state.now();
        let held = held(state, whose).await?;
        let config = {
            let mut db = state.pool().acquire().await?;
            let member = access::member(&mut db, &held.user, false, now).await;
            member.map_err(|e| match e {
                Error::Failure(_) => Trouble::NotMember,
                other => other.into(),
            })?;
            // Before anything looks at the grant, so that it stays as it is.
            if !access::addon_on(&mut db, addon(held.service)).await? {
                return Err(Trouble::SwitchedOff);
            }
            provider::config(state, &mut db, held.service).await?
        };
        let config = config.ok_or(Trouble::NotConfigured)?;
        if config.client_id != held.client {
            // The operator uses another app now, and this grant isn't for it.
            lose(state, &held.id, &held.sealed).await?;
            return Err(Trouble::Lost);
        }
        if provider::access(held.service, &held.scopes) < needs {
            return Err(Trouble::NeedsAccess);
        }
        if let Some(until) = held.resting_until.filter(|until| *until > now) {
            return Err(Trouble::Resting(until - now));
        }
        let tokens: Tokens = open(state, GRANT, held.id.as_str(), &held.sealed)?;
        // One that was just refreshed may be short-lived. It still works now.
        let margin = if renewed { 0 } else { MARGIN_MS };
        let fresh = held.expires_at.is_none_or(|at| at > now + margin);
        if fresh && rejected != Some(tokens.access.as_str()) {
            return Ok(Token {
                value: tokens.access,
                connection: held.id,
                account: held.account,
                service: held.service,
                sealed: held.sealed,
            });
        }
        if renewed || tokio::time::Instant::now() >= until {
            return Err(Trouble::Unavailable);
        }
        let Some(refresh) = tokens.refresh else {
            lose(state, &held.id, &held.sealed).await?;
            return Err(Trouble::Lost);
        };
        if let Some(lease) = lease(state, &held).await? {
            // In a task of its own: if the caller goes away now, a token that
            // GitHub has already replaced must still be saved.
            let work = renew(state.clone(), config, held, lease, refresh);
            tokio::spawn(work)
                .await
                .map_err(|_| Error::Internal(anyhow::anyhow!("a token refresh panicked")))??;
            renewed = true;
            continue;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Only one worker refreshes. Two would end each other's token at GitHub.
async fn lease(state: &State, held: &Held) -> Result<Option<String>> {
    let now = state.now();
    let lease = new_id(now).to_string();
    let taken = sqlx::query(
        "UPDATE connections SET lease = $2, lease_until = $3 WHERE id = $1 AND tokens = $4
            AND (lease_until IS NULL OR lease_until <= $5)",
    )
    .bind(held.id.as_str())
    .bind(&lease)
    .bind(now + LEASE_MS)
    .bind(&held.sealed)
    .bind(now)
    .execute(state.pool())
    .await?;
    Ok((taken.rows_affected() == 1).then_some(lease))
}

async fn renew(
    state: State,
    config: Config,
    held: Held,
    lease: String,
    refresh: String,
) -> Result<(), Trouble> {
    let id = held.id.as_str();
    let (tokens, expires_at) =
        match provider::refresh(&state, &config, held.service, &refresh).await {
            Ok(fresh) => fresh,
            Err(Refused::Dead) => {
                lose(&state, &held.id, &held.sealed).await?;
                return Err(Trouble::Lost);
            }
            Err(Refused::Unavailable) => {
                sqlx::query(
                    "UPDATE connections SET lease = NULL, lease_until = NULL
                     WHERE id = $1 AND lease = $2",
                )
                .bind(id)
                .bind(&lease)
                .execute(state.pool())
                .await?;
                return Err(Trouble::Unavailable);
            }
        };
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let saved = sqlx::query(
        "UPDATE connections SET tokens = $3, token_expires_at = $4, lease = NULL,
            lease_until = NULL, updated_at = $5 WHERE id = $1 AND lease = $2",
    )
    .bind(id)
    .bind(&lease)
    .bind(seal(&state, GRANT, id, &tokens)?)
    .bind(expires_at)
    .bind(now)
    .execute(ctx.db())
    .await?;
    if saved.rows_affected() == 0 {
        // Disconnected or connected again meanwhile. The revocation only knows
        // the old tokens, so these have to be given back too.
        let spent = revoke::Spent {
            service: held.service,
            client: &held.client,
            account: &held.account,
            tokens: &tokens,
            expires_at,
        };
        revoke::retire(&mut ctx, &spent, false, json!([])).await?;
    }
    ctx.commit().await?;
    Ok(())
}

/// Notes that a grant is gone, unless another one has replaced it, and says whether it did. From
/// then on nothing uses it, and the person is asked to connect again.
async fn lose(state: &State, id: &Id, sealed: &str) -> Result<bool> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    let row = sqlx::query_as::<_, (String, String)>(
        "UPDATE connections SET lost = 'revoked', tokens = NULL, token_expires_at = NULL,
            lease = NULL, lease_until = NULL, resting_until = NULL, strikes = 0, updated_at = $3
         WHERE id = $1 AND tokens = $2 RETURNING user_id, service",
    )
    .bind(id.as_str())
    .bind(sealed)
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let Some((user, service)) = row else {
        return Ok(false);
    };
    let (user, service) = (stored_id(user)?, provider::service(&service)?);
    forget(&mut ctx, service, id).await?;
    changed(&mut ctx, &user, service);
    seams::connection_lost(&mut ctx, &user, id).await?;
    ctx.commit().await?;
    Ok(true)
}

/// Whether this person still has to connect again, and can. A notice about it asks
/// just before it wakes them.
pub(crate) async fn is_lost(db: &mut PgConnection, user: &Id, connection: &Id) -> Result<bool> {
    let lost: Option<String> = sqlx::query_scalar(
        "SELECT service FROM connections WHERE id = $1 AND user_id = $2 AND lost IS NOT NULL",
    )
    .bind(connection.as_str())
    .bind(user.as_str())
    .fetch_optional(&mut *db)
    .await?;
    match lost {
        Some(service) => access::addon_on(db, addon(provider::service(&service)?)).await,
        None => Ok(false),
    }
}

/// Whether the person may still see what this connection brought. Ask after a
/// request and before showing its answer.
pub(crate) async fn still(state: &State, user: &Id, connection: &Id) -> Result<(), Trouble> {
    let held = held(state, Whose::Connection(connection)).await?;
    let mut db = state.pool().acquire().await?;
    access::member(&mut db, user, false, state.now()).await?;
    if held.user == *user {
        Ok(())
    } else {
        Err(Trouble::NotConnected)
    }
}

/// An answer of the service: success or "not modified".
pub(crate) struct Answer {
    pub reply: Reply,
    pub headers: HeaderMap,
    pub connection: Id,
    pub account: String,
}

impl Answer {
    pub(crate) fn json(&self) -> Result<Value, Trouble> {
        serde_json::from_slice(&self.reply.body).map_err(|_| Trouble::Unanswered)
    }
}

/// Sends a request with the person's token. An expired one is refreshed once,
/// and a limit of the service is remembered, so that nobody runs into it again.
pub(crate) async fn call(
    state: &State,
    whose: Whose<'_>,
    needs: Access,
    build: impl Fn() -> Request + Send + Sync,
) -> Result<Answer, Trouble> {
    let mut rejected: Option<String> = None;
    loop {
        let token = token(state, whose, needs, rejected.as_deref()).await?;
        let request = build().header("authorization", format!("Bearer {}", token.value));
        let sent = state.outbound().exchange(request).await;
        let (reply, headers) = sent.map_err(|_| Trouble::Unanswered)?;
        if reply.status == 401 {
            if rejected.is_some() {
                // Even a new token doesn't work. The person can have connected again since it
                // left, and nobody has refused that grant.
                let is_lost = lose(state, &token.connection, &token.sealed).await?;
                return Err(if is_lost {
                    Trouble::Lost
                } else {
                    Trouble::Unavailable
                });
            }
            rejected = Some(token.value);
            continue;
        }
        if let Some(pause) = pause(token.service, &reply, &headers, state.now()) {
            let ms = rest(state, &token.connection, pause).await?;
            let answered = reply.ok() || reply.status == 304;
            if !answered {
                return Err(Trouble::Resting(ms));
            }
        } else if reply.ok() {
            calm(state, &token.connection).await?;
        }
        return match reply.status {
            200..=299 | 304 => Ok(Answer {
                reply,
                headers,
                connection: token.connection,
                account: token.account,
            }),
            301 | 302 | 307 | 308 => Err(Trouble::Moved(reply.location.unwrap_or_default())),
            500.. => Err(Trouble::Unanswered),
            status => Err(Trouble::Refused(status)),
        };
    }
}

/// How long the service wants to be left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pause {
    Until(i64),
    /// It didn't say. Longer each time.
    Growing,
}

fn number(headers: &HeaderMap, name: &str) -> Option<i64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn pause(service: Service, reply: &Reply, headers: &HeaderMap, now: i64) -> Option<Pause> {
    let limited = match (service, reply.status) {
        (_, 429) => true,
        (Service::Github, 403) => {
            headers.contains_key("retry-after")
                || number(headers, "x-ratelimit-remaining") == Some(0)
                || says(reply, "/message", &["secondary rate limit"])
        }
        (_, 403) => says(
            reply,
            "/error/errors/0/reason",
            &[
                "rateLimitExceeded",
                "userRateLimitExceeded",
                "quotaExceeded",
            ],
        ),
        _ => false,
    };
    // The last request of the hour went through. Searches have a limit of their
    // own, which is over in a minute.
    let last = service == Service::Github
        && (reply.ok() || reply.status == 304)
        && number(headers, "x-ratelimit-remaining") == Some(0)
        && headers
            .get("x-ratelimit-resource")
            .is_some_and(|r| r == "core");
    if !limited && !last {
        return None;
    }
    if limited && let Some(seconds) = number(headers, "retry-after") {
        return Some(Pause::Until(
            now.saturating_add(seconds.saturating_mul(1000)),
        ));
    }
    if number(headers, "x-ratelimit-remaining") == Some(0)
        && let Some(reset) = number(headers, "x-ratelimit-reset")
    {
        return Some(Pause::Until(reset.saturating_mul(1000)));
    }
    Some(Pause::Growing)
}

/// Whether the reply's text at this place has one of these in it.
fn says(reply: &Reply, place: &str, words: &[&str]) -> bool {
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    let text = body.pointer(place).and_then(Value::as_str);
    text.is_some_and(|text| words.iter().any(|word| text.contains(word)))
}

/// Remembers the pause for every worker. Returns how long it is.
async fn rest(state: &State, connection: &Id, pause: Pause) -> Result<i64> {
    let now = state.now();
    let strikes: i32 = sqlx::query_scalar(
        "UPDATE connections SET strikes = least(strikes + 1, 10) WHERE id = $1 RETURNING strikes",
    )
    .bind(connection.as_str())
    .fetch_optional(state.pool())
    .await?
    .unwrap_or(1);
    // GitHub asks for at least a minute if it names no time.
    let ms = match pause {
        Pause::Until(at) => at - now,
        Pause::Growing => {
            let base = MINUTE_MS << (strikes - 1).clamp(0, 6);
            base + rand::random_range(0..=base / 4)
        }
    };
    let ms = ms.clamp(1000, MAX_REST_MS);
    let user: Option<(String, String)> = sqlx::query_as(
        "UPDATE connections SET resting_until = $2 WHERE id = $1
            AND coalesce(resting_until, 0) < $2 RETURNING user_id, service",
    )
    .bind(connection.as_str())
    .bind(now + ms)
    .fetch_optional(state.pool())
    .await?;
    if let Some((user, service)) = user {
        let mut ctx = Ctx::begin(state, None).await?;
        let service = provider::service(&service)?;
        ctx.emit(
            personal(&stored_id(user)?),
            "connection",
            json!({"service": service}),
        );
        ctx.commit().await?;
    }
    Ok(ms)
}

/// The service answers normally again.
async fn calm(state: &State, connection: &Id) -> Result<()> {
    sqlx::query("UPDATE connections SET strikes = 0 WHERE id = $1 AND strikes > 0")
        .bind(connection.as_str())
        .execute(state.pool())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn reply(status: u16, body: Value) -> Reply {
        Reply {
            status,
            location: None,
            body: body.to_string().into_bytes(),
        }
    }
    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| (name.parse().unwrap(), value.parse().unwrap()))
            .collect()
    }

    #[test]
    fn limits_of_github_are_told_from_missing_permission() {
        let github = |status, body, pairs: &[_]| {
            pause(Service::Github, &reply(status, body), &headers(pairs), NOW)
        };
        let plain = json!({"message": "Resource not accessible by integration"});
        let left = ("x-ratelimit-remaining", "12");
        assert_eq!(github(403, plain.clone(), &[left]), None);
        assert_eq!(github(404, plain.clone(), &[]), None);
        let wait = github(403, plain.clone(), &[("retry-after", "30"), left]);
        assert_eq!(wait, Some(Pause::Until(NOW + 30_000)));
        let none = [
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1800000100"),
        ];
        assert_eq!(
            github(403, plain.clone(), &none),
            Some(Pause::Until(NOW + 100_000))
        );
        let secondary = json!({"message": "You have exceeded a secondary rate limit."});
        assert_eq!(github(403, secondary, &[left]), Some(Pause::Growing));
        assert_eq!(github(429, plain, &[]), Some(Pause::Growing));
    }

    #[test]
    fn the_last_request_of_the_hour_already_rests() {
        let last = |resource| {
            let pairs = [
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "1800000100"),
                ("x-ratelimit-resource", resource),
            ];
            pause(
                Service::Github,
                &reply(200, json!({})),
                &headers(&pairs),
                NOW,
            )
        };
        assert_eq!(last("core"), Some(Pause::Until(NOW + 100_000)));
        assert_eq!(last("search"), None);
    }

    #[test]
    fn limits_of_google_are_told_from_missing_permission() {
        let google = |status, reason: &str| {
            let body = json!({"error": {"code": status, "errors": [{"reason": reason}]}});
            pause(
                Service::GoogleCalendar,
                &reply(status, body),
                &HeaderMap::new(),
                NOW,
            )
        };
        for reason in [
            "rateLimitExceeded",
            "userRateLimitExceeded",
            "quotaExceeded",
        ] {
            assert_eq!(google(403, reason), Some(Pause::Growing), "{reason}");
        }
        assert_eq!(google(429, "rateLimitExceeded"), Some(Pause::Growing));
        assert_eq!(google(403, "forbiddenForNonOrganizer"), None);
        assert_eq!(google(403, "insufficientPermissions"), None);
    }
}
