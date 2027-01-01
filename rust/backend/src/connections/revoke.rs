//! Gives grants back at the service.
use super::{
    MINUTE_MS, REVOCATION, open,
    provider::{self, Refused, Tokens},
    seal, service_name,
};
use crate::{Ctx, Error, Job, Result, Run, new_id};
use aulora_api::{Code, connections::Service};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;

/// A grant that nobody here uses any more.
pub(super) struct Spent<'a> {
    pub service: Service,
    /// The client ID that it was given to.
    pub client: &'a str,
    pub account: &'a str,
    pub tokens: &'a Tokens,
    pub expires_at: Option<i64>,
}

/// Has the grant revoked once this transaction commits. `replaced` means that
/// the same person connected the same account again.
pub(super) async fn retire(
    ctx: &mut Ctx,
    spent: &Spent<'_>,
    replaced: bool,
    channels: Value,
) -> Result<()> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let id = new_id(now);
    sqlx::query(
        "INSERT INTO connection_revocations (id, service, account_id, tokens, token_expires_at,
            replaced, channels, created_at, client_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id.as_str())
    .bind(service_name(spent.service))
    .bind(spent.account)
    .bind(seal(&state, REVOCATION, id.as_str(), spent.tokens)?)
    .bind(spent.expires_at)
    .bind(replaced)
    .bind(channels)
    .bind(now)
    .bind(spent.client)
    .execute(ctx.db())
    .await?;
    let job = Revoke { id: id.into() };
    ctx.enqueue(&job, None, now).await
}

/// Google revokes everything that an account ever granted, and GitHub is asked for that if nobody
/// uses the account. So a revocation that still waits must not end the new grant, and one that runs
/// has to finish.
pub(super) async fn make_way(ctx: &mut Ctx, service: Service, account: &str) -> Result<()> {
    let now = ctx.now;
    // The lock keeps a job from starting between the question and the answer.
    let started: Vec<Option<i64>> = sqlx::query_scalar(
        "SELECT started_at FROM connection_revocations WHERE service = $1 AND account_id = $2
         FOR UPDATE",
    )
    .bind(service_name(service))
    .bind(account)
    .fetch_all(ctx.db())
    .await?;
    let running = started.iter().flatten().any(|at| *at > now - MINUTE_MS);
    if running {
        return Err(Error::new(
            Code::Unavailable,
            "The old connection is still being closed. Try again in a minute.",
        ));
    }
    if service == Service::Github {
        // One that waits finds the new connection, and ends only its own token.
        return Ok(());
    }
    sqlx::query("DELETE FROM connection_revocations WHERE service = $1 AND account_id = $2")
        .bind(service_name(service))
        .bind(account)
        .execute(ctx.db())
        .await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(super) struct Revoke {
    id: String,
}

type Row = (String, String, String, String, Option<i64>, bool, Value);

impl Job for Revoke {
    const KIND: &'static str = "connections.revoke";
    const LANE: crate::Lane = crate::Lane::Outside;
    /// Some hours. After a week the row goes, whatever happened.
    const ATTEMPTS: i32 = 14;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let now = state.now();
        let mut db = state.pool().acquire().await?;
        let row = sqlx::query_as::<_, Row>(
            "SELECT service, client_id, account_id, tokens, token_expires_at, replaced, channels
             FROM connection_revocations WHERE id = $1",
        )
        .bind(&self.id)
        .fetch_optional(&mut *db)
        .await?;
        let Some((service, client, account, tokens, expires_at, replaced, channels)) = row else {
            return Ok(());
        };
        let only_this = replaced || in_use(&mut db, &service, &account, now).await?;
        drop(db);

        let service = provider::service(&service)?;
        let mut tokens: Tokens = open(state, REVOCATION, &self.id, &tokens)?;
        let channels = channels.as_array().cloned().unwrap_or_default();
        let ends = service == Service::Github || !only_this;
        // Only the client that got the grant can give it back.
        let config = provider::configured(state, service).await?;
        if let Some(config) = config.filter(|config| config.client_id == client)
            && (ends || !channels.is_empty())
        {
            // GitHub wants an access token that still works.
            if expires_at.is_some_and(|at| at <= now + MINUTE_MS)
                && let Some(refresh) = &tokens.refresh
            {
                match provider::refresh(state, &config, service, refresh).await {
                    Ok((fresh, expires_at)) => {
                        // Saved first, because the old pair may be dead now.
                        let sealed = seal(state, REVOCATION, &self.id, &fresh)?;
                        sqlx::query(
                            "UPDATE connection_revocations SET tokens = $2, token_expires_at = $3
                             WHERE id = $1",
                        )
                        .bind(&self.id)
                        .bind(sealed)
                        .bind(expires_at)
                        .execute(state.pool())
                        .await?;
                        tokens = fresh;
                    }
                    Err(Refused::Dead) => return self.done(run).await,
                    Err(Refused::Unavailable) => {
                        return Err(Error::new(Code::Unavailable, "The service doesn't answer."));
                    }
                }
            }
            for channel in &channels {
                provider::stop_channel(state, &tokens.access, channel).await;
            }
            if ends && let Some(only_this) = self.begin(run, service, &account).await? {
                provider::revoke(state, &config, service, &tokens, only_this).await?;
                if !only_this {
                    // It took along what somebody has agreed to since, and couldn't activate
                    // meanwhile. They begin again. So does whoever's code is just being traded:
                    // nobody knows yet whose account that is, so their visit remembers this one,
                    // beside every other that ended meanwhile, and doesn't take a grant of any of
                    // them any more. No account's ID has a line break.
                    sqlx::query(
                        "UPDATE connection_visits
                         SET account_id = concat_ws(chr(10), account_id, $2::text)
                         WHERE service = $1 AND gift IS NULL AND ticket_hash IS NULL
                            AND state_hash IS NULL",
                    )
                    .bind(service_name(service))
                    .bind(&account)
                    .execute(state.pool())
                    .await?;
                    sqlx::query(
                        "DELETE FROM connection_visits
                         WHERE service = $1 AND account_id = $2 AND gift IS NOT NULL",
                    )
                    .bind(service_name(service))
                    .bind(&account)
                    .execute(state.pool())
                    .await?;
                }
            }
        }
        self.done(run).await
    }
}

/// Whether someone here uses the account: the same person again, or another one.
async fn in_use(db: &mut PgConnection, service: &str, account: &str, now: i64) -> Result<bool> {
    let found = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM connections
            WHERE service = $1 AND account_id = $2 AND tokens IS NOT NULL)
         OR EXISTS (SELECT 1 FROM connection_visits
            WHERE service = $1 AND account_id = $2 AND gift IS NOT NULL AND expires_at > $3)",
    )
    .bind(service)
    .bind(account)
    .bind(now)
    .fetch_one(db)
    .await?;
    Ok(found)
}

impl Revoke {
    /// Asks again who uses the account, right before the service hears of it: a new token or many
    /// channels can have taken minutes, and somebody can have connected the account since. If
    /// everything of the account ends, nobody connects it from here on, see [`make_way`].
    ///
    /// True if only this token ends. Nothing if nothing may.
    async fn begin(&self, run: &Run, service: Service, account: &str) -> Result<Option<bool>> {
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        // Whoever connects the account now holds this row, or waits for it.
        let replaced: Option<bool> = sqlx::query_scalar(
            "SELECT replaced FROM connection_revocations WHERE id = $1 FOR UPDATE",
        )
        .bind(&self.id)
        .fetch_optional(ctx.db())
        .await?;
        let Some(replaced) = replaced else {
            return Ok(None);
        };
        let only_this = replaced || in_use(ctx.db(), service_name(service), account, now).await?;
        sqlx::query("UPDATE connection_revocations SET started_at = $2 WHERE id = $1")
            .bind(&self.id)
            .bind((!only_this).then_some(now))
            .execute(ctx.db())
            .await?;
        ctx.commit().await?;
        // Google can't end only one.
        Ok((service == Service::Github || !only_this).then_some(only_this))
    }

    async fn done(&self, run: &Run) -> Result<()> {
        sqlx::query("DELETE FROM connection_revocations WHERE id = $1")
            .bind(&self.id)
            .execute(run.state.pool())
            .await?;
        Ok(())
    }
}
