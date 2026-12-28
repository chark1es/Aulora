//! What happens to a meeting by itself: it opens, and it ends.
use super::{
    MeetingMoment, STREAM, guests, plan,
    store::{self, Row},
    watch,
};
use crate::{Ctx, Job, Result, Run, State, access, calls, stored_id};
use aulora_api::{Id, meetings::MeetingStatus};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

/// Comes back to a meeting when it opens or ends.
#[derive(Serialize, Deserialize)]
pub(super) struct Turn {
    meeting: Id,
}

impl Job for Turn {
    const KIND: &'static str = "meetings.turn";

    async fn run(self, run: &Run) -> Result<()> {
        advance(&run.state, &self.meeting).await
    }
}

pub(super) async fn plan(ctx: &mut Ctx, meeting: &Row) -> Result<()> {
    let at = match meeting.status {
        MeetingStatus::Scheduled => meeting.opens_at(),
        MeetingStatus::Open => meeting.ends_at(),
        MeetingStatus::Ended | MeetingStatus::Cancelled => return Ok(()),
    };
    let job = Turn {
        meeting: meeting.id.clone(),
    };
    ctx.enqueue(&job, Some(meeting.id.as_str()), at).await
}

/// Opens or ends a meeting if it is due. Doing it twice changes nothing.
async fn advance(state: &State, id: &Id) -> Result<()> {
    // Not `Run::begin`, because commands lock a meeting before its jobs.
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    let meeting = store::lock(ctx.db(), id).await?;
    let Some(mut meeting) = meeting.filter(Row::is_live) else {
        return Ok(());
    };
    if now >= meeting.ends_at() {
        close(&mut ctx, &meeting, MeetingStatus::Ended).await?;
        watch::tell(&mut ctx, &meeting, MeetingMoment::Ended).await?;
        return ctx.commit().await;
    }
    if meeting.status == MeetingStatus::Scheduled && now >= meeting.opens_at() {
        open(&mut ctx, &mut meeting).await?;
    }
    plan(&mut ctx, &meeting).await?;
    ctx.commit().await
}

/// Lets people in from now on.
pub(super) async fn open(ctx: &mut Ctx, meeting: &mut Row) -> Result<()> {
    let now = ctx.now;
    sqlx::query("UPDATE meetings SET status = 'open', updated_at = $2 WHERE id = $1")
        .bind(meeting.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    meeting.status = MeetingStatus::Open;
    plan::changed(ctx, &meeting.id);
    let people = plan::concerned(ctx.db(), meeting, None).await?;
    watch::tell(ctx, meeting, MeetingMoment::Opened { people }).await?;
    access::audit(ctx, "scheduledCall.openDue", Some(&meeting.id), json!({})).await
}

/// Ends a meeting and its call, and sends everyone away who still waits.
pub(super) async fn close(ctx: &mut Ctx, meeting: &Row, status: MeetingStatus) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "UPDATE meetings SET status = $2, updated_at = $3,
            ended_at = CASE WHEN $2 = 'ended' THEN $3 END,
            cancelled_at = CASE WHEN $2 = 'cancelled' THEN $3 END WHERE id = $1",
    )
    .bind(meeting.id.as_str())
    .bind(store::status_name(status))
    .bind(now)
    .execute(ctx.db())
    .await?;
    sqlx::query("DELETE FROM meeting_waiting WHERE meeting_id = $1")
        .bind(meeting.id.as_str())
        .execute(ctx.db())
        .await?;
    if let Some(call) = &meeting.call {
        calls::finish_call(ctx, call).await?;
    }
    plan::changed(ctx, &meeting.id);
    ctx.emit(STREAM, "waiting", json!({"meeting": meeting.id}));
    Ok(())
}

/// Someone's access changed, so their copies may have to go.
#[derive(Serialize, Deserialize)]
pub(super) struct Copies {}

impl Copies {
    pub async fn check(ctx: &mut Ctx) -> Result<()> {
        let now = ctx.now;
        ctx.enqueue(&Self {}, Some("all"), now).await
    }
}

impl Job for Copies {
    const KIND: &'static str = "meetings.copies";

    async fn run(self, run: &Run) -> Result<()> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT c.meeting_id FROM meeting_copies c JOIN meetings m
                ON m.id = c.meeting_id WHERE m.status IN ('scheduled', 'open')",
        )
        .fetch_all(run.state.pool())
        .await?;
        for id in ids {
            let mut ctx = Ctx::begin(&run.state, None).await?;
            if let Some(meeting) = store::lock(ctx.db(), &stored_id(id)?).await? {
                plan::refresh_copies(&mut ctx, &meeting).await?;
            }
            ctx.commit().await?;
        }
        Ok(())
    }
}

/// Finds what a lost job left behind.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "meetings.sweep";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let mut db = state.pool().acquire().await?;
        let live = store::live(&mut db).await?;
        drop(db);
        let now = state.now();
        for meeting in live {
            let due = match meeting.status {
                MeetingStatus::Scheduled => meeting.opens_at(),
                _ => meeting.ends_at(),
            };
            if due > now {
                continue;
            }
            // One that can't be handled must not stop the others.
            if let Err(e) = advance(state, &meeting.id).await {
                drop(e.into_failure());
            }
        }
        sqlx::query("DELETE FROM meeting_waiting WHERE expires_at <= $1")
            .bind(now)
            .execute(state.pool())
            .await?;
        guests::sweep(state).await
    }
}
