//! Google Calendar through people's own accounts. See the README of
//! `connections`.
mod busy;
mod deliver;
mod keep;
mod meetings;
mod pick;
mod push;
mod repeat;
mod respond;
mod seen;
mod series;
mod sync;
mod view;
mod wire;
mod write;

#[cfg(test)]
pub(crate) use meetings::{Meeting, drop_meeting, put_meeting};
pub(crate) use push::channels;

use crate::{
    Ctx, Error, Handle, Job, Module, Result, Run, access,
    connections::{Trouble, sees_busy},
    limit, stored_id,
};
use aulora_api::{
    Id,
    access::Addon,
    calendar::{
        Calendars, Create, Delete, Events, GetWrite, MAX_SELECTED, Refresh, Respond, Role, Select,
        Update,
    },
};
use axum::{Router, routing::post};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const CALENDAR: &str = "calendar.calendar";
const EVENT: &str = "calendar.event";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How often to ask without notifications, and with them, because they can get
/// lost.
const POLL_MS: i64 = 10 * 60 * 1000;
const PUSHED_MS: i64 = 60 * 60 * 1000;

/// Starts following a new or renewed connection.
pub(crate) async fn connected(ctx: &mut Ctx, connection: &Id) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO calendar_lists (connection_id, due_at) VALUES ($1, $2)
         ON CONFLICT (connection_id) DO UPDATE SET due_at = $2",
    )
    .bind(connection.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    let job = sync::List {
        connection: connection.clone(),
    };
    ctx.enqueue(&job, Some(connection.as_str()), now).await?;
    // Changes that waited for more access or a new grant.
    meetings::again(ctx, Some(connection)).await
}

/// The addon is on again: changes and copies of meetings that waited are sent now.
pub(crate) async fn switched_on(ctx: &mut Ctx) -> Result<()> {
    write::again(ctx).await?;
    meetings::again(ctx, None).await
}

/// Removes the events that were read through a grant that has ended. Which
/// calendars someone chose stays, for when they connect again.
pub(crate) async fn forget(ctx: &mut Ctx, connection: &Id) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM calendars WHERE connection_id = $1")
        .bind(connection.as_str())
        .fetch_all(ctx.db())
        .await?;
    for id in ids {
        clear(ctx, &id).await?;
    }
    // Nobody can stop these without a token. They end by themselves.
    sqlx::query("DELETE FROM calendar_channels WHERE connection_id = $1")
        .bind(connection.as_str())
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// Forgets a calendar's events and where its read stood.
async fn clear(ctx: &mut Ctx, calendar: &str) -> Result<()> {
    for sql in [
        "UPDATE calendars SET sync_token = NULL, page_token = NULL, full_run = NULL, since = NULL,
            synced_at = NULL, limited = false, kept_from = NULL, kept_to = NULL,
            busy_until = NULL, refused_role = NULL WHERE id = $1",
        "DELETE FROM calendar_events WHERE calendar_id = $1",
        "DELETE FROM calendar_busy WHERE calendar_id = $1",
        "UPDATE calendar_channels SET calendar_id = NULL WHERE calendar_id = $1",
    ] {
        sqlx::query(sql).bind(calendar).execute(ctx.db()).await?;
    }
    Ok(())
}

/// How many calendars this person shows. Nobody else changes that before the transaction ends.
/// Ask before a calendar is locked.
async fn selected(ctx: &mut Ctx, user: &Id) -> Result<usize> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('calendar.select:' || $1, 0))")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM calendars c JOIN connections n ON n.id = c.connection_id
         WHERE n.user_id = $1 AND c.selected",
    )
    .bind(user.as_str())
    .fetch_one(ctx.db())
    .await?;
    Ok(usize::try_from(count).unwrap_or(usize::MAX))
}

/// One of the caller's calendars, which stays until the command commits.
struct Own {
    role: Role,
    scopes: Vec<String>,
}

async fn own(ctx: &mut Ctx, calendar: &Id) -> Result<Own> {
    let user = ctx.user()?;
    access::require_addon(ctx.db(), Addon::Calendar).await?;
    let row = sqlx::query_as::<_, (String, Vec<String>, bool)>(
        "SELECT c.role, n.scopes, n.tokens IS NOT NULL
         FROM calendars c JOIN connections n ON n.id = c.connection_id
         WHERE c.id = $1 AND n.user_id = $2 FOR SHARE",
    )
    .bind(calendar.as_str())
    .bind(user.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let (role, scopes, active) = row.ok_or_else(Error::not_found)?;
    if !active {
        return Err(Trouble::Lost.into());
    }
    Ok(Own {
        role: sync::role(&role),
        scopes,
    })
}

impl Handle for Select {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::member(ctx.db(), &user, false, now).await?;
        let is_full = self.selected && selected(ctx, &user).await? >= MAX_SELECTED;
        let own = own(ctx, &self.calendar).await?;
        if self.selected && own.role == Role::FreeBusy && !sees_busy(&own.scopes) {
            return Err(Error::invalid(
                "Aulora may not ask yet when others are busy. Connect Google Calendar again \
                 and allow it.",
            ));
        }
        let changed = sqlx::query(
            "UPDATE calendars SET selected = $2, due_at = $3 WHERE id = $1 AND selected <> $2",
        )
        .bind(self.calendar.as_str())
        .bind(self.selected)
        .bind(now)
        .execute(ctx.db())
        .await?;
        if changed.rows_affected() == 0 {
            return Ok(());
        }
        if is_full {
            return Err(Error::invalid(format!(
                "Aulora shows up to {MAX_SELECTED} of your calendars. Turn another one off first."
            )));
        }
        if self.selected {
            sync::ask(ctx, &self.calendar, now).await?;
        } else {
            clear(ctx, self.calendar.as_str()).await?;
        }
        let data = serde_json::json!({"calendar": self.calendar});
        ctx.emit(crate::connections::personal(&user), "calendar", data);
        Ok(())
    }
}

impl Handle for Refresh {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::member(ctx.db(), &user, false, now).await?;
        access::require_addon(ctx.db(), Addon::Calendar).await?;
        limit::take(ctx.db(), now, &format!("calendar-refresh:{user}"), 3, 6).await?;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT c.id FROM calendars c JOIN connections n ON n.id = c.connection_id
             WHERE n.user_id = $1 AND n.tokens IS NOT NULL AND c.selected ORDER BY c.id",
        )
        .bind(user.as_str())
        .fetch_all(ctx.db())
        .await?;
        for id in ids {
            sync::ask(ctx, &stored_id(id)?, now).await?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Prune {}
impl Job for Prune {
    const KIND: &'static str = "calendar.prune";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let mut db = run.state.pool().acquire().await?;
        let on = access::addon_on(&mut db, Addon::Calendar).await?;
        // A change that waits for the addon stays, however long that takes.
        sqlx::query(
            "DELETE FROM calendar_writes WHERE created_at <= $1 AND ($2 OR state <> 'sending')",
        )
        .bind(run.state.now() - 7 * DAY_MS)
        .bind(on)
        .execute(&mut *db)
        .await?;
        Ok(())
    }
}

pub fn module() -> Module {
    Module::new()
        .migration(
            1200,
            "calendar",
            include_str!("../../migrations/1200_calendar.sql"),
        )
        .migration(
            1201,
            "calendar kept",
            include_str!("../../migrations/1201_calendar_kept.sql"),
        )
        .migration(
            1202,
            "calendar more",
            include_str!("../../migrations/1202_calendar_more.sql"),
        )
        .migration(
            1203,
            "calendar refused",
            include_str!("../../migrations/1203_calendar_refused.sql"),
        )
        .migration(
            1204,
            "calendar steps",
            include_str!("../../migrations/1204_calendar_steps.sql"),
        )
        .migration(
            1205,
            "calendar versions",
            include_str!("../../migrations/1205_calendar_versions.sql"),
        )
        .sealed("calendars", "details", CALENDAR, "id")
        // `sync::record` in SQL.
        .sealed(
            "calendar_events",
            "details",
            EVENT,
            "calendar_id || '/' || external_id",
        )
        .sealed("calendar_writes", "draft", write::DRAFT, "id")
        // `meetings::record` in SQL.
        .sealed(
            "calendar_meetings",
            "draft",
            meetings::DRAFT,
            "meeting_id || '/' || user_id",
        )
        .sealed(
            "calendar_meetings",
            "known",
            meetings::DRAFT,
            "meeting_id || '/' || user_id",
        )
        .sealed(
            "calendar_meetings",
            "sent",
            meetings::DRAFT,
            "meeting_id || '/' || user_id",
        )
        .query::<Calendars>()
        .query::<Events>()
        .query::<GetWrite>()
        .command::<Select>()
        .command::<Refresh>()
        .command::<Create>()
        .command::<Update>()
        .command::<Delete>()
        .command::<Respond>()
        .job::<sync::List>()
        .job::<sync::Pull>()
        .job::<sync::Sweep>()
        .job::<push::Stop>()
        .job::<write::Deliver>()
        .job::<meetings::Mirror>()
        .watch_meetings::<meetings::Copies>()
        .job::<Prune>()
        .routes(Router::new().route(push::NOTIFY, post(push::notify)))
}
