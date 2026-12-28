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

/// The same for a guest who was admitted to this call.
pub(in crate::meetings) async fn guest_ticket(
    state: &State,
    db: &mut PgConnection,
    call: &Id,
    guest: &Id,
    now: i64,
) -> Result<AudioTicket> {
    if !settings::is_on(db).await? {
        return Err(not_running());
    }
    let found = session::running(db, call).await?;
    let found = found.ok_or_else(not_running)?;
    ticket(state, db, &found, &speaker(guest, true), now).await
}

pub(in crate::meetings) async fn guest_is_out(
    db: &mut PgConnection,
    transcript: &Id,
    guest: &Id,
) -> Result<bool> {
    Ok(opted_out(db, transcript, &speaker(guest, true)).await? == Some(true))
}

/// The first time counts, so that saying it twice can't let anything back in.
async fn set_out(ctx: &mut Ctx, transcript: &Id, speaking: &str, out: bool) -> Result<bool> {
    let now = ctx.now;
    let done = sqlx::query(
        "UPDATE transcript_speakers s SET opted_out_at =
            CASE WHEN $3 THEN coalesce(s.opted_out_at, $4) END
         FROM transcripts t WHERE t.id = s.transcript_id AND t.id = $1 AND t.status <> 'ended'
         AND s.speaker = $2",
    )
    .bind(transcript.as_str())
    .bind(speaking)
    .bind(out)
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(done.rows_affected() > 0)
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
    guest: &Id,
    out: bool,
) -> Result<()> {
    let found = session::running(ctx.db(), call).await?;
    let found = found.ok_or_else(not_running)?;
    match set_out(ctx, &found.id, &speaker(guest, true), out).await? {
        true => Ok(()),
        false => Err(not_running()),
    }
}
