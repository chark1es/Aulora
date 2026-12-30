//! The server's encryption keys, from the version registry in Postgres.
use crate::{
    Env, Inner, Outbound, Request, Settings, State,
    waiting::{FIRST, longer},
};
use anyhow::{Context, anyhow, bail};
use aulora_crypto::{
    BoxFuture, ConfigError, Error as KeyError, HttpClient, HttpRequest, HttpResponse, KeyState,
    Keyring, NewVersion, ProviderError, ProviderKind, Providers, Registry, Remote, RotationError,
    Secret, Status, StoreError, TransportFailed, VersionRecord, rotate,
};
use sqlx::{PgConnection, PgPool};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Weak},
    time::Duration,
};

/// For one request to a key manager, with its redirects.
const TIMEOUT: Duration = Duration::from_secs(15);
/// How often a running server looks whether another key is active.
const FOLLOW: Duration = Duration::from_secs(60);

/// Where the operator's variables say that each key comes from.
pub(crate) fn providers(settings: &Settings) -> Result<Providers, ConfigError> {
    let remote = Remote::new(Arc::new(Bridge(settings.outbound.clone())), TIMEOUT);
    let lookup = |name: &str| settings.env.get(name).map(str::to_owned);
    Providers::from_env(&lookup, &remote)
}

/// The registered keys as they are, to look at. It registers nothing, and a
/// key that can't be used is no error.
pub(crate) async fn inspect(pool: &PgPool, settings: &Settings) -> anyhow::Result<Keyring> {
    let records = PgRegistry(pool.clone()).list().await;
    let records = records.map_err(|e| anyhow!(e))?;
    Ok(Keyring::load(&providers(settings)?, &records).await)
}

/// Makes the configured version the active one. Every server process must have
/// been started with it before, or it can't read what the others write. Within
/// [`FOLLOW`] each of them seals with it too.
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

/// Whether an exported key opens this version, with nothing of the settings of now. `text` has the
/// form of `AULORA_RETIRED_KEYS` with this version alone. The proof stays in the registry also
/// after the version was removed.
pub(crate) async fn proves(
    pool: &PgPool,
    settings: &Settings,
    version: &str,
    text: &str,
) -> anyhow::Result<()> {
    let mut given: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(text).context("that isn't an exported key")?;
    let entry = given.remove(version);
    let entry = entry.filter(|_| given.is_empty());
    let entry =
        entry.with_context(|| format!("that isn't the export of version {version} alone"))?;
    let alone = Settings {
        env: Env::new(entry).with("AULORA_ENCRYPTION_KEY_VERSION", version),
        ..settings.clone()
    };
    let row = sqlx::query_as::<_, Row>(
        "SELECT version, provider, kek_id, status, key_check FROM encryption_keys
         WHERE version = $1",
    )
    .bind(version)
    .fetch_optional(pool)
    .await?;
    let row = row.with_context(|| format!("this server knows no key version {version}"))?;
    let record = record(row).map_err(|e| anyhow!(e))?;
    let ring = Keyring::load(&providers(&alone)?, &[record]).await;
    match ring.readiness().pop().map(|key| key.state) {
        Some(KeyState::Ready) => Ok(()),
        Some(KeyState::Blocked(e)) => bail!("it doesn't open version {version}: {e}"),
        _ => bail!("nothing here proves that it is the key of version {version}"),
    }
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
            match usable(&ring, &active) {
                Err(e) if settings.without_keys => eprintln!("{e:#}"),
                result => result?,
            }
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
            Err(e) => {
                let kind = settings.env.get("AULORA_EKM_PROVIDER");
                let error = first_failed(e, kind.and_then(ProviderKind::parse));
                if settings.without_keys {
                    eprintln!("{error:#}");
                    return Ok(ring);
                }
                return Err(error);
            }
        }
    }
}

/// The key manager gives no key now and may later, for example because Vault is
/// sealed after a restart. No other error gets better by waiting.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Away(String);

impl fmt::Display for Away {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the encryption key isn't available: {}", self.0)
    }
}

impl std::error::Error for Away {}

pub(crate) fn may_pass(error: &KeyError) -> bool {
    let KeyError::KeyUnavailable { cause, .. } = error else {
        return false;
    };
    match cause {
        ProviderError::Timeout | ProviderError::Transport => true,
        // A wrong token or an unknown key is 400, 403 or 404.
        ProviderError::Status(status) => matches!(*status, 408 | 412 | 425 | 429 | 500..=599),
        _ => false,
    }
}

/// Why a key can't be used, and what to do about the usual reason.
pub(crate) fn explain(kind: Option<ProviderKind>, error: &KeyError) -> String {
    match error {
        KeyError::KeyUnavailable {
            cause: ProviderError::Status(503),
            ..
        } if kind == Some(ProviderKind::Vault) => {
            "Vault is sealed or under maintenance. If it is the bundled one, run \
             `auloractl vault unseal`"
                .into()
        }
        _ => error.to_string(),
    }
}

fn first_failed(error: RotationError, kind: Option<ProviderKind>) -> anyhow::Error {
    let away = match &error {
        RotationError::Key(e) if may_pass(e) => Some(explain(kind, e)),
        RotationError::NotRecoverable(versions) => {
            versions.iter().find_map(|version| match &version.state {
                KeyState::Blocked(e) if may_pass(e) => Some(explain(Some(version.provider), e)),
                _ => None,
            })
        }
        _ => None,
    };
    match away {
        Some(why) => Away(why).into(),
        None => anyhow::Error::new(error).context("the first encryption key can't be used"),
    }
}

/// Without the active key nothing can be stored. Data under another version
/// that can't be read only fails where it's needed.
fn usable(ring: &Keyring, active: &str) -> anyhow::Result<()> {
    let versions = ring.readiness();
    let blocked = versions.iter().filter_map(|version| match &version.state {
        KeyState::Blocked(error) => Some((version, error)),
        _ => None,
    });
    let (this, older): (Vec<_>, Vec<_>) =
        blocked.partition(|(version, _)| version.version == active);
    if let Some((version, error)) = this.first() {
        let why = explain(Some(version.provider), error);
        if may_pass(error) {
            return Err(Away(why).into());
        }
        bail!("the active encryption key can't be used: {why}");
    }
    for (version, error) in older {
        let why = explain(Some(version.provider), error);
        eprintln!(
            "encryption key version {} can't be used: {why}",
            version.version
        );
    }
    Ok(())
}

/// The versions that may come back, each with the reason why it is missing.
fn missing(ring: &Keyring) -> BTreeMap<String, String> {
    let versions = ring.readiness().into_iter();
    versions
        .filter_map(|version| match &version.state {
            KeyState::Blocked(e) if may_pass(e) => {
                let why = explain(Some(version.provider), e);
                Some((version.version, why))
            }
            _ => None,
        })
        .collect()
}

/// Keeps trying to get the older keys whose manager is away, until each is here
/// or known to be lost. What they sealed can then be read without a restart.
/// `settings` must have the real client, also on a server that is held.
pub(crate) async fn open_missing(state: State, settings: Settings) {
    let mut away = missing(state.keys());
    let Ok(providers) = providers(&settings) else {
        return;
    };
    let registry = PgRegistry(state.pool().clone());
    let mut delay = FIRST;
    while !away.is_empty() {
        tokio::time::sleep(delay).await;
        delay = longer(delay);
        if state.pool().is_closed() {
            return;
        }
        let Ok(mut records) = registry.list().await else {
            continue;
        };
        records.retain(|record| away.contains_key(&record.version));
        state.keys().retry(&providers, &records).await;
        let still = missing(state.keys());
        for key in state.keys().readiness() {
            let Some(before) = away.get(&key.version) else {
                continue;
            };
            let version = &key.version;
            match (still.get(version), &key.state) {
                (Some(why), _) if why == before => {}
                (Some(why), _) => eprintln!("encryption key version {version} is away: {why}"),
                (None, KeyState::Blocked(e)) => {
                    eprintln!("encryption key version {version} can't be used: {e}");
                }
                (None, _) => eprintln!("encryption key version {version} is there"),
            }
        }
        away = still;
    }
}

/// Whether an older key is only away for now. What it sealed can wait for it.
pub(crate) fn some_away(ring: &Keyring) -> bool {
    !missing(ring).is_empty()
}

/// Follows a rotation, which another process makes. Until then this one goes on with
/// the old key, and everything stays readable. A server that was started without the
/// new key keeps the old one, because it could seal nothing otherwise.
pub(crate) async fn follow(server: Weak<Inner>, settings: Settings) {
    let mut told = None;
    loop {
        tokio::time::sleep(FOLLOW).await;
        let Some(state) = server.upgrade().map(State) else {
            return;
        };
        if state.pool().is_closed() {
            return;
        }
        let Ok(records) = PgRegistry(state.pool().clone()).list().await else {
            continue;
        };
        let active = records.iter().find(|key| key.status == Status::Active);
        let Some(active) = active.map(|key| key.version.clone()) else {
            continue;
        };
        let Ok(providers) = providers(&settings) else {
            continue;
        };
        if catch_up(state.keys(), &providers, &records, &active).await {
            continue;
        }
        if state.keys().active_version().as_ref() != Some(&active) && told.as_ref() != Some(&active)
        {
            eprintln!(
                "encryption key version {active} is active, and this server was started without \
                 it. Restart it with the new settings. Until then it seals with the old key"
            );
            told = Some(active);
        }
    }
}

fn is_ready(ring: &Keyring, version: &str) -> bool {
    let mut keys = ring.readiness().into_iter();
    keys.any(|key| key.version == version && key.state == KeyState::Ready)
}

/// Seals with `active` from now on, if its key is here. Says whether it does. The key that
/// was checked is the one that is used: its manager could be away when asked again. If the
/// ring names a version whose key it doesn't have, this gets it.
async fn catch_up(
    ring: &Keyring,
    providers: &Providers,
    records: &[VersionRecord],
    active: &str,
) -> bool {
    if ring.active_version().as_deref() == Some(active) && is_ready(ring, active) {
        return true;
    }
    let fresh = Keyring::load(providers, records).await;
    if !is_ready(&fresh, active) {
        return false;
    }
    ring.adopt(fresh);
    eprintln!("new data is sealed with encryption key version {active} now");
    true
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

pub(crate) struct PgRegistry(pub PgPool);

/// Until the end of the transaction nobody else changes which keys there are.
pub(crate) async fn lock(db: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('encryption_keys', 0))")
        .execute(db)
        .await?;
    Ok(())
}

impl PgRegistry {
    async fn changed(&self, sql: &'static str, values: &[&str]) -> Result<bool, StoreError> {
        let mut statement = sqlx::query(sql);
        for value in values {
            statement = statement.bind(*value);
        }
        Ok(statement.execute(&self.0).await?.rows_affected() == 1)
    }
}

type Row = (String, String, String, String, Option<String>);

fn record((version, provider, kek_id, status, check): Row) -> Result<VersionRecord, StoreError> {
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
}

impl Registry for PgRegistry {
    async fn list(&self) -> Result<Vec<VersionRecord>, StoreError> {
        let rows = sqlx::query_as::<_, Row>(
            "SELECT version, provider, kek_id, status, key_check FROM encryption_keys
             WHERE removed_at IS NULL",
        )
        .fetch_all(&self.0)
        .await?;
        rows.into_iter().map(record).collect()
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
        lock(&mut tx).await?;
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
            "UPDATE encryption_keys SET status = 'active', retired_at = NULL,
                checked_at = NULL, used_by = '[]', unused_since = NULL
             WHERE version = $1 AND key_check = $2 AND removed_at IS NULL",
        )
        .bind(version)
        .bind(check)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() != 1 {
            return Ok(false);
        }
        // It may have been the active one before. Since then others have sealed too. And
        // a move to another version that was cut short begins anew if it ever goes on.
        sqlx::query(
            "UPDATE reseal_cursors SET last_id = '', moved = 0, failed = 0, finished_at = NULL",
        )
        .execute(&mut *tx)
        .await?;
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

/// Activates the key that these variables describe, as an operator's rotation
/// does.
#[cfg(test)]
pub(crate) async fn rotate_to(state: &crate::State, env: &crate::Env) -> anyhow::Result<()> {
    let remote = Remote::new(Arc::new(Bridge(state.outbound().clone())), TIMEOUT);
    let lookup = |name: &str| env.get(name).map(str::to_owned);
    let providers = Providers::from_env(&lookup, &remote)?;
    rotate(state.keys(), &providers, &PgRegistry(state.pool().clone())).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support;
    use aulora_crypto::{Context, KeyProvider, Local, RootKey};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A key manager that can be away.
    struct Manager {
        key: Local,
        away: AtomicBool,
    }

    impl KeyProvider for Manager {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Vault
        }
        fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
            if self.away.load(Ordering::SeqCst) {
                return Box::pin(async { Err(ProviderError::Status(503)) });
            }
            self.key.unwrap_root()
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_exported_key_has_to_open_its_version_by_itself() {
        let Some(server) = support::server(vec![]).await else {
            return;
        };
        let (pool, settings) = (server.state.pool(), server.state.settings());
        let active = server.state.keys().active_version().unwrap();
        let proves = async |text: String| proves(pool, settings, &active, &text).await;
        let export = |version: &str, key: &str, more: &str| {
            format!(
                r#"{{"{version}":{{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"{key}"{more}}}}}"#
            )
        };
        let good = export(&active, support::KEY, "");
        proves(good.clone()).await.unwrap();
        // A sound key, only not this one. It would open none of the backups.
        let other = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
        let wrong = proves(export(&active, other, "")).await.unwrap_err();
        assert!(wrong.to_string().contains("doesn't open"), "{wrong}");
        for bad in [
            "{}".to_owned(),
            "not JSON".to_owned(),
            // The settings of now have the key, and those of a new machine won't.
            format!(r#"{{"{active}":{{}}}}"#),
            export("unknown", support::KEY, ""),
            export(&active, support::KEY, r#","VAULT_ADDR":7"#),
            good.replacen('{', r#"{"other":{},"#, 1),
        ] {
            assert!(proves(bad.clone()).await.is_err(), "{bad}");
        }
        server.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_ring_without_its_active_key_gets_it_once_the_manager_is_back() {
        let Some(server) = support::server(vec![]).await else {
            return;
        };
        let records = PgRegistry(server.state.pool().clone()).list().await;
        let records = records.unwrap();
        let active = server.state.keys().active_version().unwrap();
        let root = RootKey::from_encryption_key(support::KEY).unwrap();
        let manager = Arc::new(Manager {
            key: Local::new(root),
            away: AtomicBool::new(true),
        });
        let providers = Providers::new(active.as_str(), "kek", manager.clone());
        let ring = Keyring::load(&providers, &records).await;
        let seals = |ring: &Keyring| ring.seal_string(&Context::new("test").record("a"), "x");
        // It names the right version, and that isn't enough.
        assert_eq!(ring.active_version(), Some(active.clone()));
        assert!(!catch_up(&ring, &providers, &records, &active).await);
        assert!(seals(&ring).is_err());
        manager.away.store(false, Ordering::SeqCst);
        assert!(catch_up(&ring, &providers, &records, &active).await);
        manager.away.store(true, Ordering::SeqCst);
        assert!(catch_up(&ring, &providers, &records, &active).await);
        assert!(seals(&ring).is_ok());
        server.close().await;
    }
}
