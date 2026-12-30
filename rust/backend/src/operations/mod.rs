//! Running the server: backups, restores, updates and what an operator can ask
//! at the machine. See the README next to this file.
mod archive;
mod backup;
pub mod cli;
mod coolify;
mod database;
mod doctor;
mod host;
mod jobs;
mod off_site;
mod relay;
mod replaced;
mod restore;
mod store;
#[cfg(test)]
mod tests;
mod vault;

pub(crate) use backup::space;
pub use doctor::watch_calls;
pub(crate) use doctor::{Effort, Finding, Level, encryption, examine};
pub(crate) use jobs::{Queue, requeue};
pub(crate) use replaced::{may_delete_objects, objects_stay, replaced_since, why_it_matters};

use crate::{
    Answer, Ctx, Env, Error, Handle, Module, Result, View, access, administration, identity,
    stored_id,
};
use aulora_api::{
    Id,
    operations::{
        Backup, BackupState, BackupTrigger, Backups, GetUpdates, RequestBackup, RequestUpdate,
        SwitchNights, UpdateAction, UpdatePhase, UpdateProvider, Updates,
    },
};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection};

/// The updater reports every few seconds. After this it counts as gone.
const HOST_TIMEOUT_MS: i64 = 30_000;

pub fn module() -> Module {
    Module::new()
        .migration(
            1601,
            "operations",
            include_str!("../../migrations/1601_operations.sql"),
        )
        .migration(
            1603,
            "nights",
            include_str!("../../migrations/1603_nights.sql"),
        )
        .migration(
            1604,
            "recovery",
            include_str!("../../migrations/1604_recovery.sql"),
        )
        .migration(
            1606,
            "given up",
            include_str!("../../migrations/1606_given_up.sql"),
        )
        .migration(
            1607,
            "without vault",
            include_str!("../../migrations/1607_without_vault.sql"),
        )
        .migration(
            1608,
            "ways back",
            include_str!("../../migrations/1608_ways_back.sql"),
        )
        .migration(
            1609,
            "approved versions",
            include_str!("../../migrations/1609_approved_versions.sql"),
        )
        .migration(
            1610,
            "dump schema",
            include_str!("../../migrations/1610_dump_schema.sql"),
        )
        .migration(
            1611,
            "dump shape",
            include_str!("../../migrations/1611_dump_shape.sql"),
        )
        .kept("host_updates")
        .query::<Backups>()
        .command::<RequestBackup>()
        .command::<SwitchNights>()
        .query::<GetUpdates>()
        .command::<RequestUpdate>()
        .job::<coolify::Step>()
}

/// Reads a row by the names of the fields.
macro_rules! row {
    ($name:ident { $($field:ident: $type:ty,)* }) => {
        struct $name {
            $($field: $type,)*
        }
        impl<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> for $name {
            fn from_row(row: &'r sqlx::postgres::PgRow) -> sqlx::Result<Self> {
                Ok(Self {
                    $($field: sqlx::Row::try_get(row, stringify!($field))?,)*
                })
            }
        }
    };
}

row!(BackupRow {
    id: String,
    trigger: String,
    state: String,
    requested_at: i64,
    finished_at: Option<i64>,
    bytes: Option<i64>,
    name: Option<String>,
    one_disk: bool,
    message: Option<String>,
    checked_at: Option<i64>,
    check_passed: Option<bool>,
});

impl Answer for Backups {
    async fn run(self, view: &mut View) -> Result<Vec<Backup>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        let rows: Vec<BackupRow> = sqlx::query_as(
            "SELECT id, trigger, state, requested_at, finished_at, bytes, name, one_disk, message,
                checked_at, check_passed FROM backup_runs ORDER BY requested_at DESC LIMIT 50",
        )
        .fetch_all(view.db())
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(Backup {
                    id: stored_id(row.id)?,
                    trigger: match row.trigger.as_str() {
                        "scheduled" => BackupTrigger::Scheduled,
                        "update" => BackupTrigger::Update,
                        _ => BackupTrigger::Manual,
                    },
                    state: match row.state.as_str() {
                        "requested" => BackupState::Requested,
                        "running" => BackupState::Running,
                        "succeeded" => BackupState::Succeeded,
                        "incomplete" => BackupState::Incomplete,
                        _ => BackupState::Failed,
                    },
                    requested_at: row.requested_at,
                    finished_at: row.finished_at,
                    bytes: row.bytes,
                    name: row.name,
                    one_disk: row.one_disk,
                    message: row.message,
                    checked_at: row.checked_at,
                    check_passed: row.check_passed,
                })
            })
            .collect()
    }
}

/// Queues a backup, or finds the one that already waits. If that is for an update now, it
/// becomes one, because retention must not remove the way back from it.
async fn queue_backup(
    db: &mut PgConnection,
    now: i64,
    trigger: &str,
    user: Option<&Id>,
) -> Result<Id> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO backup_runs AS b (id, trigger, state, requested_by, requested_at)
         VALUES ($1, $2, 'requested', $3, $4)
         ON CONFLICT (state) WHERE state = 'requested' DO UPDATE SET trigger =
            CASE WHEN excluded.trigger = 'update' THEN 'update' ELSE b.trigger END
         RETURNING id",
    )
    .bind(crate::new_id(now).as_str())
    .bind(trigger)
    .bind(user.map(Id::as_str))
    .bind(now)
    .fetch_one(db)
    .await?;
    stored_id(id)
}

/// Whether the deployment wants nightly backups at all. Within that an owner decides.
pub(crate) fn nights_allowed(env: &Env) -> bool {
    env.get("BACKUP_ENABLED") != Some("false")
}

impl Handle for SwitchNights {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        if !nights_allowed(ctx.state.env()) {
            return Err(Error::conflict(
                "Whoever runs this server has turned nightly backups off with BACKUP_ENABLED.",
            ));
        }
        let changed = sqlx::query(
            "UPDATE installation SET nights_off_since = CASE WHEN $1 THEN NULL ELSE $2::bigint END
             WHERE (nights_off_since IS NULL) <> $1",
        )
        .bind(self.on)
        .bind(now)
        .execute(ctx.db())
        .await?;
        if changed.rows_affected() == 0 {
            return Ok(());
        }
        administration::changed(ctx, "overview");
        // As 1.x called it.
        let metadata = json!({"enabled": self.on});
        access::audit(ctx, "instance.backups.update", None, metadata).await
    }
}

impl Handle for RequestBackup {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        let id = queue_backup(ctx.db(), now, "manual", Some(&user)).await?;
        access::audit(ctx, "instance.backup.request", Some(&id), json!({})).await?;
        Ok(id)
    }
}

row!(UpdateRow {
    request: Option<String>,
    phase: String,
    step: Option<String>,
    latest_version: Option<String>,
    notes: Option<String>,
    error: Option<String>,
    automatic: bool,
    checked_at: Option<i64>,
    seen_at: Option<i64>,
    deployment: Option<String>,
    started_at: Option<i64>,
});

/// What the host is doing about a request.
fn working(request: &str) -> &'static str {
    match request {
        "download" => "downloading",
        "install" => "installing",
        _ => "checking",
    }
}

impl UpdateRow {
    async fn read(db: &mut PgConnection, lock: bool) -> Result<Self> {
        let sql = format!(
            "SELECT request, phase, step, latest_version, notes, error, automatic, checked_at,
                seen_at, deployment, started_at FROM host_updates{}",
            if lock { " FOR UPDATE" } else { "" }
        );
        Ok(sqlx::query_as(AssertSqlSafe(sql)).fetch_one(db).await?)
    }

    fn busy(&self) -> bool {
        self.request.is_some()
            || matches!(
                self.phase.as_str(),
                "checking" | "downloading" | "installing"
            )
    }

    fn connected(&self, now: i64) -> bool {
        self.seen_at.is_some_and(|at| now - at < HOST_TIMEOUT_MS)
    }
}

impl Answer for GetUpdates {
    async fn run(self, view: &mut View) -> Result<Updates> {
        let (user, now) = (view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        let row = UpdateRow::read(view.db(), false).await?;
        let coolify = coolify::Config::from_env(view.state.env());
        let (provider, connected, problem) = match coolify {
            None => (UpdateProvider::Host, row.connected(now), None),
            Some(Ok(_)) => (UpdateProvider::Coolify, true, None),
            Some(Err(problem)) => (UpdateProvider::Coolify, false, Some(problem)),
        };
        // One that the host hasn't taken yet is under way too. Whoever waits for the answer
        // would stop looking otherwise.
        let phase = match &row.request {
            Some(request) => working(request),
            None => row.phase.as_str(),
        };
        Ok(Updates {
            provider,
            current_version: view.state.settings().version.clone(),
            latest_version: row.latest_version,
            notes: row.notes,
            phase: match phase {
                "checking" => UpdatePhase::Checking,
                "downloading" => UpdatePhase::Downloading,
                "ready" => UpdatePhase::Ready,
                "installing" => UpdatePhase::Installing,
                _ => UpdatePhase::Idle,
            },
            step: row.step,
            error: problem.or(row.error),
            automatic: row.automatic,
            checked_at: row.checked_at,
            connected,
            held: view.state.held().map(str::to_owned),
        })
    }
}

impl Handle for RequestUpdate {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_owner(ctx.db(), &user, now).await?;
        // It stops the server for a while, so an unlocked computer isn't enough.
        if self.action == UpdateAction::Install {
            identity::confirmed(ctx).await?;
        }
        let row = UpdateRow::read(ctx.db(), true).await?;
        let state = ctx.state.clone();
        let action = match self.action {
            UpdateAction::Check => "check",
            UpdateAction::Download => "download",
            UpdateAction::Install => "install",
        };
        if row.busy() {
            return Err(Error::conflict("An update operation is already running."));
        }
        // What was on the screen can be old by now, and this can't be undone without a loss.
        let is_shown = self.version.is_some() && self.version == row.latest_version;
        if self.action == UpdateAction::Install && !is_shown {
            return Err(Error::conflict(
                "Another version is offered now. Read what is new in it, and install it then.",
            ));
        }
        match coolify::Config::from_env(state.env()) {
            Some(config) => {
                config.map_err(Error::conflict)?;
                coolify::begin(ctx, self.action, &row).await?;
            }
            None => {
                if !row.connected(now) {
                    return Err(Error::conflict(
                        "Nothing on the server's machine is listening. Its operator can start \
                         `auloractl watch` there.",
                    ));
                }
                if self.action == UpdateAction::Install && row.phase != "ready" {
                    return Err(Error::conflict("Download the update first."));
                }
                sqlx::query(
                    "UPDATE host_updates SET request = $1, approved_version = $2, error = NULL",
                )
                .bind(action)
                .bind(self.version.as_deref())
                .execute(ctx.db())
                .await?;
            }
        }
        let details = json!({"action": action});
        access::audit(ctx, "instance.update.request", None, details).await
    }
}
