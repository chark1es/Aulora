//! The 2.0 server. See the README for how a feature plugs in.
// Unit tests share `tests/support`, which names this crate from outside.
#[cfg(test)]
extern crate self as aulora_backend;

mod access;
mod address;
mod administration;
mod attachments;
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
mod files;
mod github;
mod http;
mod hub;
mod identity;
pub mod import;
mod installation;
mod jobs;
mod keys;
mod legacy;
mod licensing;
pub mod limit;
mod mail;
mod meetings;
mod module;
mod notes;
mod notifications;
pub mod operations;
mod outbound;
mod people;
mod reseal;
mod roles;
mod seats;
mod seen;
mod session;
mod socket;
pub mod stopping;
// Once for all unit tests, because Clippy refuses a file that is two modules.
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;
mod trouble;
mod usage;
mod view;
mod waiting;
mod webhooks;

pub use address::{Address, Proxies};
pub use calls::{Admission, CallInfo, CallMoment, CallWatch, Silencer, Unheard, without_speak};
pub use chat::{Happening, MessageHook, Posted};
pub use command::{Ctx, check, execute};
pub use env::Env;
pub use error::{Error, Result};
pub use files::{
    PAGE_WORKER, WORKER, WorkerHealth, document_worker, examine_pages, examine_workers, page_worker,
};
pub use http::COOKIE;
pub use identity::{issue_setup_token, recover_factor, seed_owner};
pub use jobs::{Run, run_next, spawn_workers};
pub use meetings::{
    MeetingCopy, MeetingInfo, MeetingMoment, MeetingWatch, TranscriberHealth, transcriber_health,
};
pub use module::{Answer, Cleanup, Event, Guesses, Handle, Job, Lane, Module, Stream};
pub use outbound::{
    Delivering, Exchanging, HttpClient, Outbound, Reply, Request, Sending, Undelivered, Unreachable,
};
#[doc(hidden)]
pub use reseal::unnamed_seals;
pub use session::{Caller, new_id, stored_id, token_hash};
pub use view::{View, query};
pub use waiting::start_serving;

use aulora_api::MAX_CLIENT_FRAME;
use aulora_crypto::Keyring;
use axum::{Router, extract::DefaultBodyLimit};
use hub::Hub;
use module::Registry;
use sqlx::{
    PgPool, SqlStr,
    migrate::{Migration, MigrationType, Migrator},
};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

/// How long a revoking command waits before it answers. It is a second longer
/// than any reader may write after its last check.
pub const SETTLE: Duration = Duration::from_secs(3);
const _: () = assert!(SETTLE.as_millis() >= socket::WRITE.as_millis() + 1000);

/// The release that this was built for.
pub(crate) const VERSION: &str = match option_env!("AULORA_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// Every feature of the product, one line each.
pub fn modules() -> Vec<Module> {
    let mut modules = vec![
        access::module(),
        attachments::module(),
        calls::module(),
        chat::module(),
        files::module(),
        identity::module(),
        import::module(),
        mail::module(),
        meetings::module(),
        notifications::module(),
        people::module(),
        reseal::module(),
        board::module(),
        notes::module(),
        connections::module(),
        github::module(),
        calendar::module(),
        bots::module(),
        webhooks::module(),
        operations::module(),
        administration::module(),
        licensing::module(),
    ];
    modules.extend(rehearsal());
    modules
}

/// Only in the images that CI updates to. See `deploy/README.md`.
fn rehearsal() -> Option<Module> {
    const SQL: &str = "CREATE TABLE rehearsal (id text PRIMARY KEY)";
    cfg!(feature = "rehearsal").then(|| Module::new().migration(90_000, "rehearsal", SQL))
}

/// Also only there, in an image that CI calls unwell: it is ready for five
/// seconds, and then never again.
pub(crate) fn unwell() -> bool {
    static SINCE: OnceLock<Option<Instant>> = OnceLock::new();
    let since = || std::env::var_os("AULORA_REHEARSE_UNWELL").map(|_| Instant::now());
    cfg!(feature = "rehearsal")
        && SINCE
            .get_or_init(since)
            .is_some_and(|since| since.elapsed() > Duration::from_secs(5))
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
    /// Only for single commands such as `doctor`: a key that can't be used is
    /// something to report. A server must not serve like this.
    pub without_keys: bool,
}

impl Settings {
    pub fn new(origin: impl Into<String>) -> Self {
        Self {
            origin: origin.into(),
            version: VERSION.into(),
            min_client_version: "2.0.0".into(),
            recommended_client_version: None,
            clock: Clock::System,
            env: Env::default(),
            outbound: Outbound::system(),
            proxies: Proxies::default(),
            migrations: None,
            separate_roles: false,
            without_keys: false,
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
        settings.env = Env::process();
        // Compose passes an unset variable on as an empty one.
        if let Some(version) = settings.env.get("AULORA_MIN_CLIENT_VERSION") {
            settings.min_client_version = version.into();
        }
        settings.recommended_client_version = settings
            .env
            .get("AULORA_RECOMMENDED_CLIENT_VERSION")
            .map(str::to_owned);
        // The bundled Compose file has separate roles on localhost too.
        settings.separate_roles =
            !local || settings.env.get("AULORA_SEPARATE_ROLES") == Some("true");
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
    files: files::Cache,
    attachments: attachments::Cache,
    bodies: seats::Seats,
    connections: people::Connections,
    usage: usage::Usage,
    room: notifications::Room,
    doubts: notifications::Doubts,
    guests: usage::Guests,
    call_address: calls::MediaAddress,
    held: Option<String>,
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
    /// Why this server sends nothing to the outside, if it is a restored copy.
    pub fn held(&self) -> Option<&str> {
        self.0.held.as_deref()
    }
    /// Such a server is held for good.
    pub(crate) fn is_rehearsal(&self) -> bool {
        self.held() == Some(import::REHEARSAL)
    }
    pub(crate) fn providers(&self) -> &identity::Cache {
        &self.0.providers
    }
    pub(crate) fn files(&self) -> &files::Cache {
        &self.0.files
    }
    pub(crate) fn attachments(&self) -> &attachments::Cache {
        &self.0.attachments
    }
    /// The places for requests that aren't small. Uploads have their own.
    pub(crate) fn bodies(&self) -> &seats::Seats {
        &self.0.bodies
    }
    /// What each account is doing at this moment, for its limits.
    pub(crate) fn usage(&self) -> &usage::Usage {
        &self.0.usage
    }
    /// The places of the wakes that are under way.
    pub(crate) fn room(&self) -> &notifications::Room {
        &self.0.room
    }
    /// Wakes that were dropped because somebody seemed to be there.
    pub(crate) fn doubts(&self) -> &notifications::Doubts {
        &self.0.doubts
    }
    pub(crate) fn guests(&self) -> &usage::Guests {
        &self.0.guests
    }
    /// The sockets of this process, for presence.
    pub(crate) fn connections(&self) -> &people::Connections {
        &self.0.connections
    }
    /// Whether LiveKit sends apps to an address that they can reach.
    pub(crate) fn call_address(&self) -> &calls::MediaAddress {
        &self.0.call_address
    }
    pub(crate) fn registry(&self) -> &Registry {
        &self.0.registry
    }
    pub(crate) fn hub(&self) -> &Hub {
        &self.0.hub
    }
}

/// Every migration of these features, in order.
fn migrations(modules: &[Module]) -> anyhow::Result<Vec<Migration>> {
    let mut steps: Vec<_> = modules.iter().flat_map(|m| m.migrations.iter()).collect();
    steps.sort_by_key(|step| step.0);
    if let Some(pair) = steps.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        anyhow::bail!("migration {} is defined twice", pair[0].0);
    }
    Ok(steps
        .into_iter()
        .map(|&(version, name, sql)| {
            Migration::new(
                version,
                name.into(),
                MigrationType::Simple,
                SqlStr::from_static(sql),
                false,
            )
        })
        .collect())
}

/// Returns when the process is asked to stop.
pub async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn migrate(pool: &PgPool, modules: &[Module]) -> anyhow::Result<()> {
    Migrator {
        migrations: migrations(modules)?.into(),
        ..Migrator::DEFAULT
    }
    .run(pool)
    .await?;
    Ok(())
}

/// Migrates as the owner and gives the serving role its rights.
async fn migrate_and_grant(owner: &PgPool, role: &str, modules: &[Module]) -> anyhow::Result<()> {
    migrate(owner, modules).await?;
    let limits = roles::Limits {
        append_only: modules
            .iter()
            .flat_map(|m| &m.append_only)
            .copied()
            .collect(),
        kept: modules.iter().flat_map(|m| &m.kept).copied().collect(),
    };
    roles::grant(owner, role, &limits).await
}

/// Brings a database up to date for a server that never gets the owner's
/// password. The installer runs it before the server starts.
pub async fn prepare_database(
    owner: &PgPool,
    serving: &PgPool,
    features: Vec<Module>,
) -> anyhow::Result<()> {
    let mut modules = vec![base::module()];
    modules.extend(features);
    migrate_and_grant(owner, &roles::name(serving).await?, &modules).await?;
    roles::check(serving).await
}

/// Every migration that a server with these features runs.
pub(crate) fn migrations_of(features: Vec<Module>) -> anyhow::Result<Vec<Migration>> {
    let mut modules = vec![base::module()];
    modules.extend(features);
    migrations(&modules)
}

/// Fails unless exactly this version's migrations have run. A server that
/// can't migrate must not guess what an older or newer database means.
async fn up_to_date(pool: &PgPool, modules: &[Module]) -> anyhow::Result<()> {
    let state = installation::schema(pool, &migrations(modules)?).await?;
    match state {
        installation::Schema::Current => Ok(()),
        installation::Schema::Behind(count) => anyhow::bail!(
            "the database is behind this server by {count} migrations. Run `aulora setup-database`, \
             or set AULORA_MIGRATION_DATABASE_URL to the role that owns the tables"
        ),
        installation::Schema::Ahead(version) => anyhow::bail!(
            "the database was changed by a newer server (migration {version}). Start that version \
             again, or restore a backup from before the update"
        ),
        installation::Schema::Changed(version) => anyhow::bail!(
            "migration {version} isn't the one that this database ran. Use an official image"
        ),
    }
}

/// Makes sure that the database is what this version needs: as the owner it
/// migrates, and as a role that can't it only checks.
async fn prepare(
    pool: &PgPool,
    settings: &Settings,
    features: Vec<Module>,
) -> anyhow::Result<Vec<Module>> {
    let mut modules = vec![base::module()];
    modules.extend(features);
    match &settings.migrations {
        Some(owner) => migrate_and_grant(owner, &roles::name(pool).await?, &modules).await?,
        None if settings.separate_roles => up_to_date(pool, &modules).await?,
        None => migrate(pool, &modules).await?,
    }
    if settings.separate_roles {
        roles::check(pool).await?;
    }
    Ok(modules)
}

/// Builds the server on a prepared database. Nothing runs by itself yet.
async fn build(
    pool: PgPool,
    mut settings: Settings,
    mut modules: Vec<Module>,
) -> anyhow::Result<(Router, State)> {
    let keys = keys::load(&pool, &settings).await?;
    let mut held = installation::held(&pool, &settings).await?;
    // Also a restored copy of one, because that can't go live either.
    if import::is_rehearsal(&pool).await? {
        held = Some(import::REHEARSAL.into());
    }
    // Keys are fetched with the real client, also by a server that is held.
    let for_keys = (!settings.without_keys).then(|| settings.clone());
    if let Some(reason) = &held {
        eprintln!("nothing is sent to the outside: {reason}");
        settings.outbound = settings.outbound.held();
    }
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
        files: files::Cache::default(),
        attachments: attachments::Cache::default(),
        bodies: seats::Seats::new(http::BODIES, http::BODIES_EACH).with_visitors(http::BODIES),
        connections: people::Connections::default(),
        usage: usage::Usage::default(),
        room: notifications::Room::default(),
        doubts: notifications::Doubts::default(),
        guests: usage::Guests::default(),
        call_address: calls::MediaAddress::default(),
        held,
    }));
    connections::seams::join_drive(&state);
    let router = modules
        .into_iter()
        .filter_map(|m| m.routes)
        .fold(http::router(), Router::merge)
        // For every route that names no other limit. The framework's own is eight times that.
        .layer(DefaultBodyLimit::max(MAX_CLIENT_FRAME))
        .with_state(state.clone());
    let router = match legacy::router(&state).await? {
        Some(notice) => router.merge(notice),
        None => router,
    };
    if let Some(settings) = for_keys {
        let server = Arc::downgrade(&state.0);
        tokio::spawn(keys::follow(server, settings.clone()));
        tokio::spawn(keys::open_missing(state.clone(), settings));
    }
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
    // A version on trial does this once it is accepted.
    if installation::trial_since(state.pool()).await?.is_none() {
        jobs::schedule(&state)
            .await
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    }
    Ok((router, state))
}
