mod auth;
mod delivery;
mod socket;
mod store;

use aulora_protocol::{CONFIG, DISCOVERY, SYNC, config, discovery};
pub use auth::Session;
use axum::{Json, Router, routing::get};
pub use delivery::{Delivery, reclaim};
use sqlx::{
    PgPool, SqlStr,
    migrate::{Migration, MigrationType, Migrator},
    postgres::PgListener,
};
pub use store::{check, page, send};
use tokio::sync::watch;

pub async fn migrate(pool: &PgPool) -> anyhow::Result<()> {
    let migration = Migration::new(
        1,
        "design".into(),
        MigrationType::Simple,
        SqlStr::from_static(include_str!("../migrations/0001_design.sql")),
        false,
    );
    Migrator {
        migrations: vec![
            migration,
            Migration::new(
                2,
                "revocation".into(),
                MigrationType::Simple,
                SqlStr::from_static(include_str!("../migrations/0002_revocation.sql")),
                false,
            ),
            Migration::new(
                3,
                "session fence".into(),
                MigrationType::Simple,
                SqlStr::from_static(include_str!("../migrations/0003_session_fence.sql")),
                false,
            ),
            Migration::new(
                4,
                "session renewal".into(),
                MigrationType::Simple,
                SqlStr::from_static(include_str!("../migrations/0004_session_renewal.sql")),
                false,
            ),
        ]
        .into(),
        ..Migrator::DEFAULT
    }
    .run(pool)
    .await?;
    Ok(())
}

#[derive(Clone)]
struct State {
    pool: PgPool,
    wake: watch::Receiver<()>,
}

pub async fn app(pool: PgPool) -> anyhow::Result<Router> {
    migrate(&pool).await?;
    let mut listener = PgListener::connect_with(&pool).await?;
    listener.listen("design").await?;
    let (notify, wake) = watch::channel(());
    tokio::spawn(async move {
        while !notify.is_closed() {
            if listener.recv().await.is_err() {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            notify.send_replace(());
        }
    });
    Ok(Router::new()
        .route("/health", get(async || "ready"))
        .route(DISCOVERY, get(async || Json(discovery())))
        .route(CONFIG, get(async || Json(config())))
        .route(SYNC, get(socket::upgrade))
        .with_state(State { pool, wake }))
}
