//! A transcript from its start to its end, and who may add to it.
//!
//! **Locks.** The call, then the transcript, then a speaker. What a call tells
//! arrives with the call locked, so nothing here that answers it locks a call.
use super::{Reader, changed, settings, summary};
use crate::{
    Ctx, Error, Handle, Job, Result, Run, State,
    access::{self, Permission, Scope},
    calls,
    meetings::store as meetings,
    stored_id,
};
use aulora_api::{
    Code, Id,
    access::Addon,
    transcripts::{ModelStatus, StartTranscript, StopTranscript, SummaryStatus, TranscriptStatus},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};

/// How long the last words may take after a stop, or after someone has left.
pub(super) const GRACE_MS: i64 = 30_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// A transcript without its summary, which can be long.
#[derive(Clone, Debug)]
pub(super) struct Row {
    pub id: Id,
    pub call: Id,
    pub channel: Option<Id>,
    pub meeting: Option<Id>,
    pub started_by: Id,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub status: TranscriptStatus,
    pub ends_at: Option<i64>,
    /// Sealed.
    pub title: Option<String>,
    pub summary_status: SummaryStatus,
    pub summary_asked_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub lines: i64,
}

pub(super) const ROW: &str = "SELECT t.id, t.call_id, t.channel_id, t.meeting_id, t.started_by,
    t.started_at, t.ended_at, t.status, t.ends_at, t.title, t.summary_status, t.summary_asked_at,
    t.expires_at, t.lines FROM transcripts t";

pub(super) fn row(raw: &PgRow) -> Result<Row> {
    let maybe = |column: &str| -> Result<Option<Id>> {
        let value: Option<String> = raw.try_get(column)?;
        value.map(stored_id).transpose()
    };
    Ok(Row {
        id: stored_id(raw.try_get("id")?)?,
        call: stored_id(raw.try_get("call_id")?)?,
        channel: maybe("channel_id")?,
        meeting: maybe("meeting_id")?,
        started_by: stored_id(raw.try_get("started_by")?)?,
        started_at: raw.try_get("started_at")?,
        ended_at: raw.try_get("ended_at")?,
        status: match raw.try_get::<&str, _>("status")? {
            "active" => TranscriptStatus::Active,
            "ending" => TranscriptStatus::Ending,
            _ => TranscriptStatus::Ended,
        },
        ends_at: raw.try_get("ends_at")?,
        title: raw.try_get("title")?,
        summary_status: match raw.try_get::<&str, _>("summary_status")? {
            "pending" => SummaryStatus::Pending,
            "ready" => SummaryStatus::Ready,
            "failed" => SummaryStatus::Failed,
            _ => SummaryStatus::None,
        },
        summary_asked_at: raw.try_get("summary_asked_at")?,
        expires_at: raw.try_get("expires_at")?,
        lines: raw.try_get("lines")?,
    })
}

async fn one(db: &mut PgConnection, end: &'static str, id: &Id) -> Result<Option<Row>> {
    let found = sqlx::query(AssertSqlSafe(format!("{ROW} {end}")))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?;
    found.as_ref().map(row).transpose()
}

pub(super) async fn find(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    one(db, "WHERE t.id = $1", id).await
}

pub(super) async fn lock(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    one(db, "WHERE t.id = $1 FOR UPDATE", id).await
}

/// The transcript that a call has now, also while its last words arrive.
pub(super) async fn running(db: &mut PgConnection, call: &Id) -> Result<Option<Row>> {
    one(db, "WHERE t.call_id = $1 AND t.status <> 'ended'", call).await
}

pub(super) fn speaker(who: &Id, guest: bool) -> String {
    match guest {
        true => format!("guest:{who}"),
        false => format!("user:{who}"),
    }
}

/// Lets someone's voice into a transcript from now on. Whoever was removed and
/// may come back can speak again.
async fn authorize(db: &mut PgConnection, transcript: &Id, speaker: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO transcript_speakers (transcript_id, speaker) VALUES ($1, $2)
         ON CONFLICT (transcript_id, speaker) DO UPDATE SET left_at = NULL, blocked = false",
    )
    .bind(transcript.as_str())
    .bind(speaker)
    .execute(db)
    .await?;
    Ok(())
}

fn not_here() -> Error {
    Error::new(Code::Denied, "You aren't in this call.")
}

pub(super) async fn is_seated(db: &mut PgConnection, call: &Id, speaking: &str) -> Result<bool> {
    let people = calls::people_in(db, call).await?;
    Ok(people
        .iter()
        .any(|(who, guest)| speaker(who, *guest) == speaking))
}

impl Handle for StartTranscript {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        access::require_addon(ctx.db(), Addon::Transcription).await?;
        let (start, workspace) = (Permission::StartTranscription, Scope::Workspace);
        access::require(ctx.db(), &user, start, &workspace, now).await?;
        let over = || Error::conflict("This call has ended.");
        let call = calls::live_call(ctx.db(), &self.call).await?;
        let call = call.ok_or_else(over)?;
        if let Some(channel) = &call.channel {
            let (connect, scope) = (Permission::Connect, Scope::Channel(channel.clone()));
            access::require(ctx.db(), &user, connect, &scope, now).await?;
        }
        let id = ctx.new_id();
        // Locks the call, so that who is in it stays true.
        if !calls::set_transcript(ctx, &call.id, &id, true).await? {
            return Err(over());
        }
        if !is_seated(ctx.db(), &call.id, &speaker(&user, false)).await? {
            return Err(not_here());
        }
        if running(ctx.db(), &call.id).await?.is_some() {
            return Err(Error::conflict("This call is already being transcribed."));
        }
        let service = settings::load(ctx.db()).await?.service(&state, now);
        if service.model_status != ModelStatus::Ready {
            return Err(Error::conflict("Download a speech model first."));
        }
        if !service.installed {
            return Err(Error::conflict("The transcription service isn't running."));
        }
        if !service.ready {
            return Err(Error::conflict(
                "The transcription service has no model loaded. Download one, or restart it.",
            ));
        }
        let meeting = meetings::of_call(ctx.db(), &call.id).await?;
        sqlx::query(
            "INSERT INTO transcripts (id, call_id, channel_id, meeting_id, started_by, started_at,
                status) VALUES ($1, $2, $3, $4, $5, $6, 'active')",
        )
        .bind(id.as_str())
        .bind(call.id.as_str())
        .bind(call.channel.as_ref().map(Id::as_str))
        .bind(meeting.as_ref().map(|meeting| meeting.id.as_str()))
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        for (who, guest) in calls::people_in(ctx.db(), &call.id).await? {
            authorize(ctx.db(), &id, &speaker(&who, guest)).await?;
        }
        changed(ctx, &id);
        let about = json!({"call": call.id});
        access::audit(ctx, "transcription.start", Some(&id), about).await?;
        Ok(id)
    }
}

impl Handle for StopTranscript {
    /// Works with the addon switched off too, so that nothing is left running.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let member = access::participant(ctx.db(), &user, now).await?;
        let found = find(ctx.db(), &self.transcript).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let reader = Reader::new(&member);
        if !reader.manages && found.started_by != user {
            if !member.has(Permission::StartTranscription) {
                return Err(match reader.reads {
                    true => Error::denied(),
                    false => Error::not_found(),
                });
            }
            if !is_seated(ctx.db(), &found.call, &speaker(&user, false)).await? {
                return Err(not_here());
            }
        }
        calls::set_transcript(ctx, &found.call, &found.id, false).await?;
        if stop(ctx, &found.id).await? {
            access::audit(ctx, "transcription.stop", Some(&found.id), json!({})).await?;
        }
        Ok(())
    }
}

/// When a transcript that ends now is deleted. `None` keeps it.
async fn expiry(db: &mut PgConnection, ended_at: i64) -> Result<Option<i64>> {
    let days = settings::load(db).await?.retention_days;
    Ok((days > 0).then(|| ended_at + days * DAY_MS))
}

/// Takes only the last words from now on. Whoever calls this has already told the
/// call. Returns whether it was still running.
async fn stop(ctx: &mut Ctx, id: &Id) -> Result<bool> {
    let now = ctx.now;
    let expires_at = expiry(ctx.db(), now).await?;
    let done = sqlx::query(
        "UPDATE transcripts SET status = 'ending', ended_at = $2, ends_at = $3, expires_at = $4
         WHERE id = $1 AND status = 'active'",
    )
    .bind(id.as_str())
    .bind(now)
    .bind(now + GRACE_MS)
    .bind(expires_at)
    .execute(ctx.db())
    .await?;
    if done.rows_affected() == 0 {
        return Ok(false);
    }
    let job = Finish {
        transcript: id.clone(),
    };
    ctx.enqueue(&job, Some(id.as_str()), now + GRACE_MS).await?;
    changed(ctx, id);
    Ok(true)
}

/// Closes a transcript once its last words had time to arrive.
#[derive(Serialize, Deserialize)]
pub(super) struct Finish {
    transcript: Id,
}

impl Job for Finish {
    const KIND: &'static str = "transcripts.finish";

    async fn run(self, run: &Run) -> Result<()> {
        finish(&run.state, &self.transcript).await
    }
}

async fn finish(state: &State, id: &Id) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    let done = sqlx::query(
        "UPDATE transcripts SET status = 'ended', ends_at = NULL
         WHERE id = $1 AND status = 'ending' AND ends_at <= $2",
    )
    .bind(id.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    if done.rows_affected() == 0 {
        return Ok(());
    }
    summary::ask_if_possible(&mut ctx, id).await?;
    changed(&mut ctx, id);
    ctx.commit().await
}

/// Someone took a seat in a call.
pub(in crate::meetings) async fn arrived(ctx: &mut Ctx, call: &Id, who: &Id) -> Result<()> {
    let Some(found) = running(ctx.db(), call).await? else {
        return Ok(());
    };
    if found.status != TranscriptStatus::Active {
        return Ok(());
    }
    let people = calls::people_in(ctx.db(), call).await?;
    let guest = people.iter().any(|(id, guest)| id == who && *guest);
    authorize(ctx.db(), &found.id, &speaker(who, guest)).await
}

/// Someone left a call. Their last words may still arrive, unless a moderator put
/// them out.
pub(in crate::meetings) async fn departed(ctx: &mut Ctx, call: &Id, who: &Id) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "UPDATE transcript_speakers s SET left_at = $3, blocked = blocked OR EXISTS (
            SELECT 1 FROM call_limits WHERE call_id = $1 AND user_id = $2 AND removed)
         FROM transcripts t WHERE t.id = s.transcript_id AND t.call_id = $1
         AND t.status <> 'ended' AND s.speaker IN ('user:' || $2, 'guest:' || $2)",
    )
    .bind(call.as_str())
    .bind(who.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// A guest was removed, so nothing more of theirs is taken.
pub(in crate::meetings) async fn block(ctx: &mut Ctx, call: &Id, guest: &Id) -> Result<()> {
    sqlx::query(
        "UPDATE transcript_speakers s SET blocked = true FROM transcripts t
         WHERE t.id = s.transcript_id AND t.call_id = $1 AND t.status <> 'ended'
         AND s.speaker = $2",
    )
    .bind(call.as_str())
    .bind(speaker(guest, true))
    .execute(ctx.db())
    .await?;
    Ok(())
}

pub(in crate::meetings) async fn call_ended(ctx: &mut Ctx, call: &Id) -> Result<()> {
    if let Some(found) = running(ctx.db(), call).await? {
        stop(ctx, &found.id).await?;
    }
    Ok(())
}

/// Ends everything at once if the workspace no longer transcribes. No last words
/// are taken then, and nothing is sent away to be summarized.
pub(in crate::meetings) async fn check_addon(ctx: &mut Ctx) -> Result<()> {
    let running: Vec<(String, String)> = sqlx::query_as(
        "SELECT call_id, id FROM transcripts WHERE status <> 'ended' ORDER BY call_id",
    )
    .fetch_all(ctx.db())
    .await?;
    if running.is_empty() || settings::is_on(ctx.db()).await? {
        return Ok(());
    }
    let now = ctx.now;
    let expires_at = expiry(ctx.db(), now).await?;
    for (call, id) in running {
        let (call, id) = (stored_id(call)?, stored_id(id)?);
        calls::set_transcript(ctx, &call, &id, false).await?;
        sqlx::query(
            "UPDATE transcripts SET status = 'ended', ends_at = NULL,
                ended_at = coalesce(ended_at, $2), expires_at = coalesce(expires_at, $3)
             WHERE id = $1 AND status <> 'ended'",
        )
        .bind(id.as_str())
        .bind(now)
        .bind(expires_at)
        .execute(ctx.db())
        .await?;
        changed(ctx, &id);
    }
    Ok(())
}

/// Finds what lost jobs left behind, and those whose call is gone.
pub(super) async fn sweep(state: &State) -> Result<()> {
    let now = state.now();
    let due: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM transcripts WHERE status = 'ending' AND ends_at <= $1 LIMIT 50",
    )
    .bind(now)
    .fetch_all(state.pool())
    .await?;
    for id in due {
        finish(state, &stored_id(id)?).await?;
    }
    let mut db = state.pool().acquire().await?;
    let active: Vec<(String, String)> =
        sqlx::query_as("SELECT call_id, id FROM transcripts WHERE status = 'active'")
            .fetch_all(&mut *db)
            .await?;
    let active = active
        .into_iter()
        .map(|(call, id)| Ok::<_, Error>((stored_id(call)?, stored_id(id)?)))
        .collect::<Result<Vec<_>>>()?;
    let calls: Vec<Id> = active.iter().map(|(call, _)| call.clone()).collect();
    let live = calls::live_among(&mut db, &calls).await?;
    drop(db);
    for (call, id) in active {
        if !live.contains(&call) {
            let mut ctx = Ctx::begin(state, None).await?;
            stop(&mut ctx, &id).await?;
            ctx.commit().await?;
        }
    }
    Ok(())
}
