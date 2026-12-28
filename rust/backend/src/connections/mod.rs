//! Accounts at other services that people connect to their own: how a grant is
//! asked for, kept, refreshed, lost and given back. See the README.
mod app;
mod grant;
mod picks;
mod provider;
mod revoke;
pub(crate) mod seams;
#[cfg(test)]
mod tests;
mod visit;

pub(crate) use app::setup;
pub(crate) use aulora_api::connections::Access;
pub(crate) use grant::{Answer, Token, Trouble, Whose, call, is_lost, still};
pub(crate) use picks::{PICKED_MS, Pick, picks, require_pick};
pub(crate) use provider::{GITHUB_API, GOOGLE_API, access as allows, configured, sees_busy};

use crate::{
    Answer as Reads, Cleanup, Ctx, Error, Handle, Job, Module, Result, Run, State, View, access,
    calendar, files, github, meetings, stored_id,
};
use aulora_api::{
    Id,
    access::Addon,
    connections::{
        Account, Activate, Connection, Connections, Discard, Disconnect, GetSetup, Lost,
        RemoveGithubApp, Service, State as Standing, path,
    },
};
use aulora_crypto::Context;
use axum::{
    Router,
    routing::{get, post},
};
use grant::token;
use provider::{Gift, Tokens, service_name};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::Duration;

const MINUTE_MS: i64 = 60 * 1000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;

const GRANT: &str = "connection.grant";
const ACCOUNT: &str = "connection.account";
const GIFT: &str = "connection.gift";
const REVOCATION: &str = "connection.revocation";

/// Seals anything that people or services wrote, for one record.
pub(crate) fn seal<T: Serialize>(
    state: &State,
    scope: &'static str,
    record: &str,
    value: &T,
) -> Result<String> {
    let text = serde_json::to_string(value)?;
    let context = Context::new(scope).record(record);
    let sealed = state.keys().seal_string(&context, &text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

pub(crate) fn open<T: DeserializeOwned>(
    state: &State,
    scope: &'static str,
    record: &str,
    sealed: &str,
) -> Result<T> {
    let context = Context::new(scope).record(record);
    let text = state.keys().open_string(&context, sealed);
    let text = text.map_err(anyhow::Error::from)?;
    // Serde's message can quote what was sealed.
    serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("a sealed {scope} has another form").into())
}

pub(crate) fn personal(user: &Id) -> String {
    format!("user:{user}")
}

/// Tells the person's clients. They ask for the rest.
fn changed(ctx: &mut Ctx, user: &Id, service: Service) {
    ctx.emit(personal(user), "connection", json!({"service": service}));
}

/// The switch for a service in the workspace's settings.
fn addon(service: Service) -> Addon {
    match service {
        Service::Github => Addon::Github,
        Service::GoogleCalendar => Addon::Calendar,
        Service::GoogleDrive => Addon::Drive,
    }
}

/// Somebody has turned an addon on. While it was off, nothing was deleted, and what
/// people had asked for before waits. Here it goes on. The sweeps find the rest.
pub(crate) async fn switched_on(ctx: &mut Ctx, addon: Addon) -> Result<()> {
    match addon {
        Addon::Github => github::switched_on(ctx).await,
        Addon::Calendar => calendar::switched_on(ctx).await,
        Addon::Drive => files::switched_on(ctx).await,
        _ => Ok(()),
    }
}

/// Removes what was read through a grant that is gone.
async fn forget(ctx: &mut Ctx, service: Service, connection: &Id) -> Result<()> {
    match service {
        Service::Github => github::forget(ctx, connection).await,
        Service::GoogleCalendar => calendar::forget(ctx, connection).await,
        Service::GoogleDrive => Ok(()),
    }
}

type Row = (
    String,
    String,
    Option<String>,
    Option<String>,
    Vec<String>,
    Option<String>,
    i64,
    Option<i64>,
);

impl Reads for Connections {
    /// Also for someone who has left the workspace, because they may still
    /// want to disconnect.
    async fn run(self, view: &mut View) -> Result<Vec<Connection>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT service, id, account_id, account_name, scopes, lost, created_at, resting_until
             FROM connections WHERE user_id = $1",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        let mut list = Vec::with_capacity(Service::ALL.len());
        let on = access::settings(view.db()).await?.addons;
        for service in Service::ALL {
            let set_up = on.contains(&addon(service))
                && provider::config(&state, view.db(), service)
                    .await?
                    .is_some();
            let row = rows.iter().find(|row| row.0 == service_name(service));
            let Some((_, id, account, name, scopes, lost, created_at, resting)) = row else {
                list.push(Connection {
                    service,
                    state: if set_up {
                        Standing::NotConnected
                    } else {
                        Standing::Unavailable
                    },
                    id: None,
                    account: None,
                    access: None,
                    lost: None,
                    connected_at: None,
                    resting_until: None,
                });
                continue;
            };
            let account = match (account, name) {
                (Some(account), Some(name)) => Some(Account {
                    id: account.clone(),
                    name: open(&state, ACCOUNT, id, name)?,
                }),
                _ => None,
            };
            list.push(Connection {
                service,
                // Switched off or without its settings, a grant can still be thrown away.
                state: match lost {
                    Some(_) => Standing::Lost,
                    None if set_up => Standing::Active,
                    None => Standing::Unavailable,
                },
                id: Some(stored_id(id.clone())?),
                account,
                access: lost.is_none().then(|| provider::access(service, scopes)),
                lost: match lost.as_deref() {
                    None => None,
                    Some("retired") => Some(Lost::Retired),
                    Some(_) => Some(Lost::Revoked),
                },
                connected_at: Some(*created_at),
                resting_until: resting.filter(|until| *until > now),
            });
        }
        Ok(list)
    }
}

/// A connection as it was: ID, account, client, tokens and their end.
type Old = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
);

/// Takes a collected gift out of its visit, for the session that collected it.
async fn take(ctx: &mut Ctx, pending: &Id) -> Result<(Service, Gift)> {
    let (caller, now) = (ctx.caller()?.clone(), ctx.now);
    let row = sqlx::query_as::<_, (String, String)>(
        "DELETE FROM connection_visits WHERE id = $1 AND user_id = $2 AND session_id = $3
            AND collected AND gift IS NOT NULL AND expires_at > $4 RETURNING service, gift",
    )
    .bind(pending.as_str())
    .bind(caller.user.as_str())
    .bind(caller.session.as_str())
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let (service, gift) =
        row.ok_or_else(|| Error::invalid("This connection has ended. Start again."))?;
    let gift = open(&ctx.state, GIFT, pending.as_str(), &gift)?;
    Ok((provider::service(&service)?, gift))
}

impl Handle for Activate {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::participant(ctx.db(), &user, now).await?;
        let (service, gift) = take(ctx, &self.pending).await?;
        // The gift stays in its visit, and is given back when that ends.
        access::require_addon(ctx.db(), addon(service)).await?;
        let state = ctx.state.clone();
        let config = provider::config(&state, ctx.db(), service).await?;
        // Another app may have taken over since the person agreed.
        if config.is_none_or(|config| config.client_id != gift.client) {
            return Err(Trouble::NotConfigured.into());
        }
        revoke::make_way(ctx, service, &gift.account.id).await?;
        // Two activations wait for each other, also while there is no row yet.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("connection:{user}:{}", service_name(service)))
            .execute(ctx.db())
            .await?;
        let old = sqlx::query_as::<_, Old>(
            "SELECT id, account_id, client_id, tokens, token_expires_at FROM connections
             WHERE user_id = $1 AND service = $2 FOR UPDATE",
        )
        .bind(user.as_str())
        .bind(service_name(service))
        .fetch_optional(ctx.db())
        .await?;
        let id = match old {
            Some((id, account, client, tokens, expires_at)) => {
                if account.is_some_and(|account| account != gift.account.id) {
                    return Err(Error::conflict(
                        "That is another account. Disconnect the one that you used before first.",
                    ));
                }
                // Google keeps one grant for all tokens of an account, so there
                // is nothing to give back.
                if let (Some(client), Some(tokens), Service::Github) = (client, tokens, service) {
                    let tokens: Tokens = open(&state, GRANT, &id, &tokens)?;
                    let old = revoke::Spent {
                        service,
                        client: &client,
                        account: &gift.account.id,
                        tokens: &tokens,
                        expires_at,
                    };
                    revoke::retire(ctx, &old, true, json!([])).await?;
                }
                id
            }
            None => ctx.new_id().into(),
        };
        sqlx::query(
            "INSERT INTO connections (id, user_id, service, account_id, account_name, scopes,
                tokens, token_expires_at, created_at, updated_at, client_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9, $10)
             ON CONFLICT (id) DO UPDATE SET account_id = $4, account_name = $5, scopes = $6,
                tokens = $7, token_expires_at = $8, updated_at = $9, client_id = $10, lost = NULL, lease = NULL,
                lease_until = NULL, strikes = 0, resting_until = NULL",
        )
        .bind(&id)
        .bind(user.as_str())
        .bind(service_name(service))
        .bind(&gift.account.id)
        .bind(seal(&state, ACCOUNT, &id, &gift.account.name)?)
        .bind(&gift.scopes)
        .bind(seal(&state, GRANT, &id, &gift.tokens)?)
        .bind(gift.expires_at)
        .bind(now)
        .bind(&gift.client)
        .execute(ctx.db())
        .await?;
        let id = stored_id(id)?;
        match service {
            Service::Github => github::connected(ctx, &id).await?,
            Service::GoogleCalendar => calendar::connected(ctx, &id).await?,
            Service::GoogleDrive => {
                sqlx::query(
                    "INSERT INTO connection_picks SELECT $1, unnest($2::text[]), $3
                     ON CONFLICT (connection_id, file_id) DO UPDATE SET picked_at = $3",
                )
                .bind(id.as_str())
                .bind(&gift.picked)
                .bind(now)
                .execute(ctx.db())
                .await?;
                seams::drive_picked(ctx, &user, &id, &gift.picked).await?;
            }
        }
        changed(ctx, &user, service);
        Ok(())
    }
}

impl Handle for Discard {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (service, gift) = take(ctx, &self.pending).await?;
        revoke::retire(ctx, &gift.spent(service), false, json!([])).await
    }
}

impl Handle for Disconnect {
    /// For everyone who is signed in, also outside the workspace.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        if self.service == Service::GoogleDrive {
            seams::drive_disconnecting(ctx, &user, &self.reviewed).await?;
        }
        end(ctx, &user, self.service).await
    }
}

/// Throws the connection away and gives the grant back.
async fn end(ctx: &mut Ctx, user: &Id, service: Service) -> Result<()> {
    let state = ctx.state.clone();
    if service == Service::GoogleCalendar {
        // What is in the calendar stays there, and nothing changes it any more.
        meetings::copies_ended(ctx, user, None).await?;
    }
    let row = sqlx::query_as::<_, Old>(
        "SELECT id, account_id, client_id, tokens, token_expires_at FROM connections
         WHERE user_id = $1 AND service = $2 FOR UPDATE",
    )
    .bind(user.as_str())
    .bind(service_name(service))
    .fetch_optional(ctx.db())
    .await?;
    let Some((id, account, client, tokens, expires_at)) = row else {
        return Ok(());
    };
    if let (Some(account), Some(client), Some(tokens)) = (account, client, tokens) {
        let channels = calendar::channels(ctx.db(), &id).await?;
        // A key that is lost must not keep the grant here for good.
        match open::<Tokens>(&state, GRANT, &id, &tokens) {
            Ok(tokens) => {
                let spent = revoke::Spent {
                    service,
                    client: &client,
                    account: &account,
                    tokens: &tokens,
                    expires_at,
                };
                revoke::retire(ctx, &spent, false, channels).await?;
            }
            Err(e) => drop(e.into_failure()),
        }
    }
    sqlx::query("DELETE FROM connections WHERE id = $1")
        .bind(&id)
        .execute(ctx.db())
        .await?;
    changed(ctx, user, service);
    Ok(())
}

/// A visit that is over: its ID, service and gift.
type Ended = (String, String, Option<String>);

/// Ends unfinished visits and gives back what they brought.
async fn end_visits(ctx: &mut Ctx, rows: Vec<Ended>) -> Result<()> {
    let state = ctx.state.clone();
    for (id, service, gift) in rows {
        let Some(gift) = gift else { continue };
        match open::<Gift>(&state, GIFT, &id, &gift) {
            Ok(gift) => {
                let service = provider::service(&service)?;
                revoke::retire(ctx, &gift.spent(service), false, json!([])).await?;
            }
            Err(e) => drop(e.into_failure()),
        }
    }
    Ok(())
}

struct Personal;
impl Cleanup for Personal {
    async fn sessions(ctx: &mut Ctx, _: &Id, sessions: &[Id]) -> Result<()> {
        let sessions: Vec<&str> = sessions.iter().map(Id::as_str).collect();
        let rows: Vec<Ended> = sqlx::query_as(
            "DELETE FROM connection_visits WHERE session_id = ANY($1) RETURNING id, service, gift",
        )
        .bind(sessions)
        .fetch_all(ctx.db())
        .await?;
        end_visits(ctx, rows).await
    }

    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        let rows: Vec<Ended> = sqlx::query_as(
            "DELETE FROM connection_visits WHERE user_id = $1 RETURNING id, service, gift",
        )
        .bind(user.as_str())
        .fetch_all(ctx.db())
        .await?;
        end_visits(ctx, rows).await?;
        for service in Service::ALL {
            end(ctx, user, service).await?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Prune {}
impl Job for Prune {
    const KIND: &'static str = "connections.prune";
    const EVERY: Option<Duration> = Some(Duration::from_secs(10 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        loop {
            let mut ctx = run.begin().await?;
            let now = ctx.now;
            let rows: Vec<Ended> = sqlx::query_as(
                "DELETE FROM connection_visits WHERE id = ANY(ARRAY(
                    SELECT id FROM connection_visits WHERE expires_at <= $1
                    LIMIT 200 FOR UPDATE SKIP LOCKED))
                 RETURNING id, service, gift",
            )
            .bind(now)
            .fetch_all(ctx.db())
            .await?;
            let last = rows.is_empty();
            end_visits(&mut ctx, rows).await?;
            ctx.commit().await?;
            if last {
                break;
            }
        }
        sqlx::query("DELETE FROM connection_app_visits WHERE expires_at <= $1")
            .bind(run.state.now())
            .execute(run.state.pool())
            .await?;
        // The service never answered. The person can still revoke it there.
        sqlx::query("DELETE FROM connection_revocations WHERE created_at < $1")
            .bind(run.state.now() - 7 * DAY_MS)
            .execute(run.state.pool())
            .await?;
        let mut db = run.state.pool().acquire().await?;
        picks::forget(&mut db, run.state.now()).await
    }
}

/// Asks the service whether a grant still works, after a hint that it doesn't.
#[derive(Serialize, Deserialize)]
pub(crate) struct Check {
    pub connection: Id,
}
impl Job for Check {
    const KIND: &'static str = "connections.check";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        // Asking is enough: `call` notes it if the grant is gone.
        let whose = Whose::Connection(&self.connection);
        let probe = provider::probe(&run.state, &self.connection).await?;
        let Some(url) = probe else { return Ok(()) };
        let asked = call(&run.state, whose, Access::Read, || crate::Request::get(url));
        match asked.await {
            Err(trouble) => trouble.for_job(),
            Ok(_) => Ok(()),
        }
    }
}

/// Google's channels, as the revocation stops them.
pub(crate) fn channel(id: &str, resource: &str) -> Value {
    json!({"id": id, "resourceId": resource})
}

pub fn module() -> Module {
    let routes = Router::new()
        .route(path::START, post(visit::start))
        .route(path::GO, get(visit::go))
        .route(provider::GITHUB_CALLBACK, get(visit::github))
        .route(provider::CALENDAR_CALLBACK, get(visit::calendar))
        .route(provider::DRIVE_CALLBACK, get(visit::drive))
        .route(path::COLLECT, post(visit::collect))
        .route(path::GITHUB_APP_START, post(app::start))
        .route(path::GITHUB_APP_GO, get(app::go))
        .route(app::REGISTERED, get(app::come_back));
    Module::new()
        .migration(
            1100,
            "connections",
            include_str!("../../migrations/1100_connections.sql"),
        )
        .sealed("connections", "account_name", ACCOUNT, "id")
        .sealed("connections", "tokens", GRANT, "id")
        .sealed("connection_visits", "gift", GIFT, "id")
        .sealed("connection_revocations", "tokens", REVOCATION, "id")
        .sealed("connection_apps", "sealed", app::SEALED, "service")
        .query::<Connections>()
        .query::<GetSetup>()
        .command::<RemoveGithubApp>()
        .command::<Activate>()
        .command::<Discard>()
        .command::<Disconnect>()
        .job::<Prune>()
        .job::<Check>()
        .job::<revoke::Revoke>()
        .cleanup::<Personal>()
        .routes(routes)
}
