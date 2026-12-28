//! What meetings say about calls: who may be in one, who runs it, and that a host
//! can wait in it for the others.
use super::{guests, store, transcripts};
use crate::{Admission, CallInfo, CallMoment, CallWatch, Ctx, Error, Result};
use aulora_api::{Code, Id};
use sqlx::PgConnection;

pub(super) struct Gate;

impl CallWatch for Gate {
    async fn moment(ctx: &mut Ctx, call: &CallInfo, moment: &CallMoment) -> Result<()> {
        match moment {
            CallMoment::Joined(who) => transcripts::arrived(ctx, &call.id, who).await,
            CallMoment::Left(who) => {
                transcripts::departed(ctx, &call.id, who).await?;
                guests::left(ctx, who).await
            }
            CallMoment::Ended { .. } => {
                transcripts::call_ended(ctx, &call.id).await?;
                guests::call_ended(ctx, &call.id).await
            }
            _ => Ok(()),
        }
    }

    async fn admit(
        db: &mut PgConnection,
        call: &CallInfo,
        user: &Id,
        now: i64,
    ) -> Result<Admission> {
        let Some(meeting) = store::of_call(db, &call.id).await? else {
            return Ok(Admission::NoOpinion);
        };
        let viewer = store::viewer(db, user, now).await?;
        let standing = store::standing(db, &viewer, &meeting, now).await?;
        if !standing.allowed {
            // Whoever can't see a room of its own isn't told about it.
            return Err(match meeting.channel {
                Some(_) => Error::new(Code::Denied, "This call is invite-only. Ask a host."),
                None => Error::not_found(),
            });
        }
        if !meeting.is_open(now) && !standing.early() && meeting.is_live() {
            return Err(Error::new(Code::Denied, "This call hasn't started yet."));
        }
        Ok(Admission::Admitted)
    }

    async fn admit_guest(
        db: &mut PgConnection,
        call: &CallInfo,
        guest: &Id,
        now: i64,
    ) -> Result<Admission> {
        Ok(match guests::is_admitted(db, &call.id, guest, now).await? {
            true => Admission::Admitted,
            false => Admission::NoOpinion,
        })
    }

    async fn hosts(db: &mut PgConnection, call: &CallInfo, user: &Id, now: i64) -> Result<bool> {
        let Some(meeting) = store::of_call(db, &call.id).await? else {
            return Ok(false);
        };
        Ok(store::viewer(db, user, now).await?.hosts(&meeting))
    }

    /// A host may wait for the others for as long as the meeting lasts.
    async fn holds_open(db: &mut PgConnection, call: &CallInfo, now: i64) -> Result<bool> {
        let meeting = store::of_call(db, &call.id).await?;
        Ok(meeting.is_some_and(|meeting| meeting.is_live() && now < meeting.ends_at()))
    }
}
