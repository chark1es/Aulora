//! What owners see and change about the server itself, while it runs. See the
//! README beside this file.
//!
//! **For other features.** Read a variable that an owner can change from
//! [`environment`], and the upload limits from [`limits`]. Add your tables to
//! `COUNTED` in `counts.rs`.
mod backups;
mod checkup;
mod counts;
mod import;
mod jobs;
mod overview;
mod settings;

#[allow(unused_imports)] // Some wait for the features that will call them.
pub(crate) use settings::{
    Limits, PushRelay, environment, hold_quota, limits, proxy_refuses_parts, push_relay,
};

pub(crate) use backups::checks as backup_checks;
pub(crate) use checkup::Alarm;

use crate::{Ctx, Error, Module, Result, Stream, View, access};
use aulora_api::administration::{
    CheckNow, GetDeadJobs, GetEnvironment, GetOverview, RetryJobs, STREAM, SetStorage, path,
};
use aulora_crypto::scope;
use axum::{Router, routing::post};
use serde_json::{Value, json};

/// Tells owners who are looking that something is different now.
pub(crate) fn changed(ctx: &mut Ctx, what: &'static str) {
    ctx.emit(STREAM, what, json!({}));
}

/// Counts everything again, after a restore. What the backup had counted is old.
pub(crate) async fn recount(pool: &sqlx::PgPool, now: i64) -> Result<()> {
    let mut db = pool.acquire().await?;
    counts::measure(&mut db, now).await
}

/// For owners only. It says that something changed, and queries say what.
struct Feed;
impl Stream for Feed {
    const PREFIX: &'static str = STREAM;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        let (user, now) = (view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await
    }

    async fn snapshot(_: &mut View, _: &str) -> Result<Value> {
        Ok(json!({}))
    }
}

pub fn module() -> Module {
    let module = Module::new()
        .migration(
            1500,
            "administration",
            include_str!("../../migrations/1500_administration.sql"),
        )
        .migration(
            1501,
            "old database",
            include_str!("../../migrations/1501_old_database.sql"),
        )
        .migration(
            1502,
            "storage reservations",
            include_str!("../../migrations/1502_storage_reservations.sql"),
        )
        .sealed("instance_overrides", "sealed", scope::ENV_OVERRIDE, "key")
        .sealed("checkup", "mail_sealed", checkup::MAIL, "''")
        .kept("storage_limits")
        .kept("checkup")
        .stream::<Feed>()
        .query::<GetOverview>()
        .query::<GetDeadJobs>()
        .query::<GetEnvironment>()
        .command::<CheckNow>()
        .command::<RetryJobs>()
        .command::<SetStorage>()
        .job::<checkup::Checkup>()
        .job::<checkup::Now>()
        .routes(Router::new().route(path::SETTINGS, post(settings::change)));
    import::importers(module)
}
