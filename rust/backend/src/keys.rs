//! The server's encryption keys, from the version registry in Postgres.
use crate::{Outbound, Request, Settings};
use anyhow::{Context, anyhow, bail};
use aulora_crypto::{
    BoxFuture, HttpClient, HttpRequest, HttpResponse, KeyState, Keyring, NewVersion, ProviderKind,
    Providers, Registry, Remote, RotationError, Secret, Status, StoreError, TransportFailed,
    VersionRecord, rotate,
};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};

/// For one request to a key manager, with its redirects.
const TIMEOUT: Duration = Duration::from_secs(15);

fn providers(settings: &Settings) -> anyhow::Result<Providers> {
    let remote = Remote::new(Arc::new(Bridge(settings.outbound.clone())), TIMEOUT);
    let lookup = |name: &str| settings.env.get(name).map(str::to_owned);
    Ok(Providers::from_env(&lookup, &remote)?)
}

/// The registered keys as they are, to look at. It registers nothing, and a
/// key that can't be used is no error.
pub(crate) async fn inspect(pool: &PgPool, settings: &Settings) -> anyhow::Result<Keyring> {
    let records = PgRegistry(pool.clone()).list().await;
    let records = records.map_err(|e| anyhow!(e))?;
    Ok(Keyring::load(&providers(settings)?, &records).await)
}

/// Makes the configured version the active one. Every server process must have
/// been started with it before, or it can't read what the others write.
pub(crate) async fn rotate_now(pool: &PgPool, settings: &Settings) -> anyhow::Result<String> {
    let providers = providers(settings)?;
    let registry = PgRegistry(pool.clone());
    let records = registry.list().await.map_err(|e| anyhow!(e))?;
    let ring = Keyring::load(&providers, &records).await;
    rotate(&ring, &providers, &registry)
        .await
        .context("nothing was changed")?;
    Ok(providers.current_version().to_owned())
}

/// Loads every registered key. The first start registers the configured one.
///
/// A new key version isn't activated here, because every server process must
/// know the new key first.
pub(crate) async fn load(pool: &PgPool, settings: &Settings) -> anyhow::Result<Keyring> {
    let providers = providers(settings)?;
    let registry = PgRegistry(pool.clone());
    let mut tries = 0;
    loop {
        let records = registry.list().await.map_err(|e| anyhow!(e))?;
        let ring = Keyring::load(&providers, &records).await;
        if let Some(active) = ring.active_version() {
            report(&ring, &active)?;
            if active != providers.current_version() {
                eprintln!("encryption key version {active} stays active until a rotation");
            }
            return Ok(ring);
        }
        match rotate(&ring, &providers, &registry).await {
            Ok(_) => return Ok(ring),
            // Another process is starting too.
            Err(RotationError::Conflict) if tries < 5 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(e) => return Err(e).context("the first encryption key can't be used"),
        }
    }
}

/// Without the active key nothing can be stored. Data under another version
/// that can't be read only fails where it's needed.
fn report(ring: &Keyring, active: &str) -> anyhow::Result<()> {
    for version in ring.readiness() {
        if let KeyState::Blocked(error) = &version.state {
            if version.version == active {
                bail!("the active encryption key can't be used: {error}");
            }
            eprintln!("an older encryption key can't be used: {error}");
        }
    }
    Ok(())
}

/// Sends the requests of key managers like every other outbound request.
struct Bridge(Outbound);

impl HttpClient for Bridge {
    fn post(&self, sent: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportFailed>> {
        Box::pin(async move {
            let mut request = Request::new(axum::http::Method::POST, sent.url.clone());
            for (name, value) in sent.headers {
                let value = std::str::from_utf8(value.expose()).map_err(|_| TransportFailed)?;
                request = request.header(name, value);
            }
            request.body = sent.body.expose().to_vec();
            request.max_reply = sent.max_response_bytes;
            request.timeout = TIMEOUT;
            let reply = self.0.send(request).await.map_err(|_| TransportFailed)?;
            Ok(HttpResponse {
                url: sent.url,
                status: reply.status,
                location: reply.location,
                body: Secret::new(reply.body),
            })
        })
    }
}

struct PgRegistry(PgPool);

impl PgRegistry {
    async fn changed(&self, sql: &str, values: &[&str]) -> Result<bool, StoreError> {
        let mut statement = sqlx::query(sql);
        for value in values {
            statement = statement.bind(*value);
        }
        Ok(statement.execute(&self.0).await?.rows_affected() == 1)
    }
}

type Row = (String, String, String, String, Option<String>);

impl Registry for PgRegistry {
    async fn list(&self) -> Result<Vec<VersionRecord>, StoreError> {
        let rows = sqlx::query_as::<_, Row>(
            "SELECT version, provider, kek_id, status, key_check FROM encryption_keys",
        )
        .fetch_all(&self.0)
        .await?;
        rows.into_iter()
            .map(|(version, provider, kek_id, status, check)| {
                Ok(VersionRecord {
                    version,
                    provider: ProviderKind::parse(&provider).ok_or("unknown key provider")?,
                    kek_id,
                    status: match status.as_str() {
                        "pending" => Status::Pending,
                        "active" => Status::Active,
                        _ => Status::Retired,
                    },
                    check,
                })
            })
            .collect()
    }

    async fn prepare(&self, new: &NewVersion) -> Result<bool, StoreError> {
        self.changed(
            "INSERT INTO encryption_keys (version, provider, kek_id, status, key_check)
             VALUES ($1, $2, $3, 'pending', $4)
             ON CONFLICT (version) DO UPDATE SET provider = excluded.provider,
                 kek_id = excluded.kek_id, key_check = excluded.key_check
             WHERE encryption_keys.status = 'pending'",
            &[&new.version, new.provider.as_str(), &new.kek_id, &new.check],
        )
        .await
    }

    async fn activate(
        &self,
        version: &str,
        check: &str,
        expected: Option<&str>,
    ) -> Result<bool, StoreError> {
        let mut tx = self.0.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('encryption_keys', 0))")
            .execute(&mut *tx)
            .await?;
        let active: Option<String> =
            sqlx::query_scalar("SELECT version FROM encryption_keys WHERE status = 'active'")
                .fetch_optional(&mut *tx)
                .await?;
        if active.as_deref() != expected {
            return Ok(false);
        }
        sqlx::query(
            "UPDATE encryption_keys SET status = 'retired', retired_at = now()
             WHERE status = 'active' AND version <> $1",
        )
        .bind(version)
        .execute(&mut *tx)
        .await?;
        let done = sqlx::query(
            "UPDATE encryption_keys SET status = 'active', retired_at = NULL
             WHERE version = $1 AND key_check = $2",
        )
        .bind(version)
        .bind(check)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() != 1 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    async fn attest(&self, version: &str, check: &str) -> Result<bool, StoreError> {
        self.changed(
            "UPDATE encryption_keys SET key_check = $2 WHERE version = $1 AND key_check IS NULL",
            &[version, check],
        )
        .await
    }
}
