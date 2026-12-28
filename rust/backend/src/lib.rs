//! The 2.0 server. See the README for how a feature plugs in.
// Unit tests share `tests/support`, which names this crate from outside.
#[cfg(test)]
extern crate self as aulora_backend;

mod access;
mod address;
mod base;
mod board;
mod bots;
mod calendar;
mod calls;
mod chat;
mod command;
mod connections;
mod content;
mod env;
mod error;
mod github;
mod http;
mod hub;
mod identity;
pub mod import;
mod jobs;
mod keys;
pub mod limit;
mod mail;
mod module;
mod notes;
mod notifications;
mod outbound;
mod people;
mod roles;
mod session;
mod socket;
// Once for all unit tests, because Clippy refuses a file that is two modules.
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;
mod view;
mod webhooks;

pub use address::{Address, Proxies};
pub use calls::{Admission, CallInfo, CallMoment, CallWatch, Silencer, Unheard, without_speak};
pub use chat::{Happening, MessageHook, Posted};
pub use command::{Ctx, check, execute};
pub use env::Env;
pub use error::{Error, Result};
pub use http::COOKIE;
pub use identity::{issue_setup_token, recover_factor, seed_owner};
pub use jobs::{Run, run_next, spawn_workers};
pub use module::{Answer, Cleanup, Event, Handle, Job, Module, Stream};
pub use outbound::{
    Delivering, Exchanging, HttpClient, Outbound, Reply, Request, Sending, Undelivered, Unreachable,
};
pub use session::{Caller, new_id, stored_id, token_hash};
pub use view::{View, query};

use aulora_crypto::Keyring;
use axum::Router;
use hub::Hub;
use module::Registry;
use sqlx::{
    PgPool,
    migrate::{Migration, MigrationType, Migrator},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, SystemTime},
};

/// How long a revoking command waits before it answers. It is a second longer
/// than any reader may write after its last check.
pub const SETTLE: Duration = Duration::from_secs(3);
const _: () = assert!(SETTLE.as_millis() >= socket::WRITE.as_millis() + 1000);

/// Every feature of the product, one line each.
pub fn modules() -> Vec<Module> {
    vec![
        access::module(),
        calls::module(),
        identity::module(),
        import::module(),
        mail::module(),
        chat::module(),
        notifications::module(),
        people::module(),
        board::module(),
        notes::module(),
        connections::module(),
        github::module(),
        calendar::module(),
        bots::module(),
        webhooks::module(),
    ]
}

#[derive(Clone, Debug)]
pub struct Settings {
    /// The public address, such as `https://team.example`, without a slash.
    pub origin: String,
    pub version: String,
    pub min_client_version: String,
    pub recommended_client_version: Option<String>,
    pub clock: Clock,
    /// Feature settings are read from here, never from the process.
    pub env: Env,
    pub outbound: Outbound,
    pub proxies: Proxies,
    /// Connects as the role that owns the tables. Without it, the server's own
    /// connection runs the migrations.
    pub migrations: Option<PgPool>,
    /// Refuses to start if the server's role could change the tables.
    pub separate_roles: bool,
}

impl Settings {
    pub fn new(origin: impl Into<String>) -> Self {
        Self {
            origin: origin.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            min_client_version: "2.0.0".into(),
            recommended_client_version: None,
            clock: Clock::System,
            env: Env::default(),
            outbound: Outbound::system(),
            proxies: Proxies::default(),
            migrations: None,
            separate_roles: false,
        }
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let origin = std::env::var("AULORA_SITE_URL")
            .map_err(|_| anyhow::anyhow!("set AULORA_SITE_URL to the public address"))?;
        let origin = origin.trim_end_matches('/');
        let local = ["http://localhost", "http://127.0.0.1"]
            .iter()
            .any(|start| {
                origin
                    .strip_prefix(start)
                    .is_some_and(|port| port.is_empty() || port.starts_with(':'))
            });
        let host = origin.split_once("://").map_or("", |(_, host)| host);
        anyhow::ensure!(
            (local || origin.starts_with("https://"))
                && !host.is_empty()
                && !host.contains(['/', '@', '?', '#']),
            "AULORA_SITE_URL must be an https origin without a path"
        );
        let mut settings = Self::new(origin);
        if let Ok(version) = std::env::var("AULORA_MIN_CLIENT_VERSION") {
            settings.min_client_version = version;
        }
        settings.recommended_client_version =
            std::env::var("AULORA_RECOMMENDED_CLIENT_VERSION").ok();
        settings.env = Env::process();
        settings.separate_roles = !local;
        if let Some(list) = settings.env.get("AULORA_TRUSTED_PROXIES") {
            settings.proxies = Proxies::parse(list)?;
        }
        Ok(settings)
    }
}

/// Milliseconds since 1970. Tests hold it still or move it.
#[derive(Clone, Debug)]
pub enum Clock {
    System,
    Manual(Arc<AtomicI64>),
}

impl Clock {
    pub fn now(&self) -> i64 {
        match self {
            Self::System => SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
            Self::Manual(now) => now.load(Ordering::SeqCst),
        }
    }
}

struct Inner {
    pool: PgPool,
    registry: Registry,
    hub: Hub,
    settings: Settings,
    keys: Keyring,
    providers: identity::Cache,
    connections: people::Connections,
}

/// Shared by every request, socket and job.
#[derive(Clone)]
pub struct State(Arc<Inner>);

impl State {
    pub fn pool(&self) -> &PgPool {
        &self.0.pool
    }
    pub fn settings(&self) -> &Settings {
        &self.0.settings
    }
    pub fn now(&self) -> i64 {
        self.0.settings.clock.now()
    }
    pub fn env(&self) -> &Env {
        &self.0.settings.env
    }
    pub fn outbound(&self) -> &Outbound {
        &self.0.settings.outbound
    }
    /// Seals and opens what is stored encrypted.
    pub fn keys(&self) -> &Keyring {
        &self.0.keys
    }
    pub(crate) fn providers(&self) -> &identity::Cache {
        &self.0.providers
    }
    /// The sockets of this process, for presence.
    pub(crate) fn connections(&self) -> &people::Connections {
        &self.0.connections
    }
    pub(crate) fn registry(&self) -> &Registry {
        &self.0.registry
    }
    pub(crate) fn hub(&self) -> &Hub {
        &self.0.hub
    }
}

async fn migrate(pool: &PgPool, modules: &[Module]) -> anyhow::Result<()> {
    let mut steps: Vec<_> = modules.iter().flat_map(|m| m.migrations.iter()).collect();
    steps.sort_by_key(|step| step.0);
    if let Some(pair) = steps.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        anyhow::bail!("migration {} is defined twice", pair[0].0);
    }
    let migrations: Vec<Migration> = steps
        .into_iter()
        .map(|&(version, name, sql)| {
            Migration::new(
                version,
                name.into(),
                MigrationType::Simple,
                sql.into(),
                false,
            )
        })
        .collect();
    Migrator {
        migrations: migrations.into(),
        ..Migrator::DEFAULT
    }
    .run(pool)
    .await?;
    Ok(())
}

/// Brings the database up to date and gives the server's role its rights.
async fn prepare(
    pool: &PgPool,
    settings: &Settings,
    features: Vec<Module>,
) -> anyhow::Result<Vec<Module>> {
    let mut modules = vec![base::module()];
    modules.extend(features);
    let owner = settings.migrations.as_ref().unwrap_or(pool);
    migrate(owner, &modules).await?;
    if settings.migrations.is_some() {
        let append_only: Vec<_> = modules
            .iter()
            .flat_map(|m| &m.append_only)
            .copied()
            .collect();
        roles::grant(owner, pool, &append_only).await?;
    }
    if settings.separate_roles {
        roles::check(pool).await?;
    }
    Ok(modules)
}

/// Builds the server on a prepared database. Nothing runs by itself yet.
async fn build(
    pool: PgPool,
    settings: Settings,
    mut modules: Vec<Module>,
) -> anyhow::Result<(Router, State)> {
    let keys = keys::load(&pool, &settings).await?;
    let registry = Registry::new(&mut modules, &settings.env);
    let hub = Hub::start(&pool)
        .await
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let state = State(Arc::new(Inner {
        pool,
        registry,
        hub,
        settings,
        keys,
        providers: identity::Cache::default(),
        connections: people::Connections::default(),
    }));
    let router = modules
        .into_iter()
        .filter_map(|m| m.routes)
        .fold(http::router(), Router::merge)
        .with_state(state.clone());
    Ok((router, state))
}

/// Brings the database up to date and builds the server. Workers are separate,
/// see [`spawn_workers`]. It refuses while an import from 1.x is unfinished or
/// unverified.
pub async fn start(
    pool: PgPool,
    settings: Settings,
    features: Vec<Module>,
) -> anyhow::Result<(Router, State)> {
    let modules = prepare(&pool, &settings, features).await?;
    import::may_start(&pool, &settings).await?;
    let (router, state) = build(pool, settings, modules).await?;
    jobs::schedule(&state)
        .await
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok((router, state))
}
