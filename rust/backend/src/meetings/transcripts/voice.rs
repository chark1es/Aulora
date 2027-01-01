//! Each person's own voice: the ticket that opens their stream, and keeping
//! themselves out of a transcript.
use super::{
    Runtime,
    session::{self, Row, speaker},
    settings,
};
use crate::{Answer, Ctx, Error, Handle, Result, State, View, access};
use aulora_api::{
    Code, Id,
    access::Addon,
    transcripts::{AudioTicket, GetAudioTicket, OptOut, TranscriptStatus},
};
use sqlx::PgConnection;

fn not_running() -> Error {
    Error::conflict("This call isn't being transcribed.")
}

async fn opted_out(db: &mut PgConnection, transcript: &Id, speaking: &str) -> Result<Option<bool>> {
    Ok(sqlx::query_scalar(
        "SELECT opted_out_at IS NOT NULL FROM transcript_speakers
         WHERE transcript_id = $1 AND speaker = $2 AND NOT blocked",
    )
    .bind(transcript.as_str())
    .bind(speaking)
    .fetch_optional(db)
    .await?)
}

async fn ticket(
    state: &State,
    db: &mut PgConnection,
    transcript: &Row,
    speaking: &str,
    now: i64,
) -> Result<AudioTicket> {
    let runtime = Runtime::of(state.env())
        .ok_or_else(|| Error::conflict("This server has no transcription service."))?;
    if transcript.status != TranscriptStatus::Active {
        return Err(not_running());
    }
    if !session::is_seated(db, &transcript.call, speaking).await? {
        return Err(Error::not_found());
    }
    if opted_out(db, &transcript.id, speaking).await? != Some(false) {
        return Err(Error::new(
            Code::Denied,
            "Your voice is kept out of this transcript.",
        ));
    }
    let (id, call) = (&transcript.id, &transcript.call);
    Ok(runtime.ticket(id, call, speaking, transcript.started_at, now))
}

impl Answer for GetAudioTicket {
    /// Needs a seat and nothing else: whoever speaks may be written down without
    /// being allowed to read it.
    async fn run(self, view: &mut View) -> Result<AudioTicket> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_addon(db, Addon::Transcription).await?;
        let found = session::find(db, &self.transcript).await?;
        let found = found.ok_or_else(Error::not_found)?;
        ticket(&state, db, &found, &speaker(&user, false), now).await
    }
}

/// The transcript that a guest names, if it is one of the call that they were admitted to.
async fn of_call(db: &mut PgConnection, call: &Id, transcript: &Id) -> Result<Row> {
    let found = session::find(db, transcript).await?;
    found
        .filter(|found| found.call == *call)
        .ok_or_else(not_running)
}

/// The same for a guest who was admitted to this call, and for the transcript whose notice they
/// have read. Their page can be behind, and another one can have begun since.
pub(in crate::meetings) async fn guest_ticket(
    state: &State,
    db: &mut PgConnection,
    call: &Id,
    transcript: &Id,
    guest: &Id,
    now: i64,
) -> Result<AudioTicket> {
    if !settings::is_on(db).await? {
        return Err(not_running());
    }
    let found = of_call(db, call, transcript).await?;
    ticket(state, db, &found, &speaker(guest, true), now).await
}

pub(in crate::meetings) async fn guest_is_out(
    db: &mut PgConnection,
    transcript: &Id,
    guest: &Id,
) -> Result<bool> {
    Ok(opted_out(db, transcript, &speaker(guest, true)).await? == Some(true))
}

/// The first time counts, so that saying it twice can't let anything back in. What was said in
/// between stays out after they have come back, too: it can still be on its way.
async fn set_out(ctx: &mut Ctx, transcript: &Id, speaking: &str, out: bool) -> Result<bool> {
    let now = ctx.now;
    let was: Option<bool> = sqlx::query_scalar(
        "SELECT s.opted_out_at IS NOT NULL FROM transcript_speakers s
         JOIN transcripts t ON t.id = s.transcript_id
         WHERE t.id = $1 AND t.status <> 'ended' AND s.speaker = $2 FOR UPDATE OF s",
    )
    .bind(transcript.as_str())
    .bind(speaking)
    .fetch_optional(ctx.db())
    .await?;
    let Some(was) = was else {
        return Ok(false);
    };
    if was == out {
        return Ok(true);
    }
    sqlx::query(
        "UPDATE transcript_speakers SET opted_out_at = $3
         WHERE transcript_id = $1 AND speaker = $2",
    )
    .bind(transcript.as_str())
    .bind(speaking)
    .bind(out.then_some(now))
    .execute(ctx.db())
    .await?;
    let silence = match out {
        true => {
            "INSERT INTO transcript_silences (transcript_id, speaker, from_at) VALUES ($1, $2, $3)
             ON CONFLICT (transcript_id, speaker, from_at) DO UPDATE SET until_at = NULL"
        }
        false => {
            "UPDATE transcript_silences SET until_at = $3
             WHERE transcript_id = $1 AND speaker = $2 AND until_at IS NULL"
        }
    };
    sqlx::query(silence)
        .bind(transcript.as_str())
        .bind(speaking)
        .bind(now)
        .execute(ctx.db())
        .await?;
    Ok(true)
}

impl Handle for OptOut {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let speaking = speaker(&ctx.user()?, false);
        match set_out(ctx, &self.transcript, &speaking, self.out).await? {
            true => Ok(()),
            false => Err(Error::not_found()),
        }
    }
}

pub(in crate::meetings) async fn guest_opts_out(
    ctx: &mut Ctx,
    call: &Id,
    transcript: &Id,
    guest: &Id,
    out: bool,
) -> Result<()> {
    let found = of_call(ctx.db(), call, transcript).await?;
    match set_out(ctx, &found.id, &speaker(guest, true), out).await? {
        true => Ok(()),
        false => Err(not_running()),
    }
}
