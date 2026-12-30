//! What meetings say about calls: who may be in one, who runs it, and that a host
//! can wait in it for the others.
use super::{guests, store, transcripts};
use crate::{Admission, CallInfo, CallMoment, CallWatch, Ctx, Error, Result};
use aulora_api::{Code, Id};
use sqlx::PgConnection;

pub(super) struct Gate;

/// Whether someone may be in the call of a meeting now.
pub(super) fn welcomes(meeting: &store::Row, standing: store::Standing, now: i64) -> bool {
    standing.allowed && (meeting.is_open(now) || standing.early() || !meeting.is_live())
}

impl CallWatch for Gate {
    async fn moment(ctx: &mut Ctx, call: &CallInfo, moment: &CallMoment) -> Result<()> {
        match moment {
            CallMoment::Joined(who) => {
                transcripts::arrived(ctx, &call.id, who).await?;
                guests::tell_again(ctx, Some(who), Some(&call.id)).await
            }
            CallMoment::Left(who) => {
                transcripts::departed(ctx, &call.id, who).await?;
                guests::left(ctx, who).await?;
                guests::tell_again(ctx, Some(who), Some(&call.id)).await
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
        if !welcomes(&meeting, standing, now) {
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
        let meeting = store::of_call(db, &call.id).await?;
        let Some(meeting) = meeting.filter(|meeting| meeting.runs(now)) else {
            return Ok(false);
        };
        Ok(store::viewer(db, user, now).await?.hosts(&meeting))
    }

    /// Whoever planned the meeting, for as long as they may run it.
    async fn leads(db: &mut PgConnection, call: &CallInfo, now: i64) -> Result<Vec<Id>> {
        let meeting = store::of_call(db, &call.id).await?;
        let Some(meeting) = meeting.filter(|meeting| meeting.runs(now)) else {
            return Ok(Vec::new());
        };
        match store::viewer(db, &meeting.created_by, now).await {
            Ok(viewer) if viewer.hosts(&meeting) => Ok(vec![meeting.created_by]),
            Ok(_) | Err(Error::Failure(_)) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// A host may wait for the others for as long as the meeting lasts.
    async fn holds_open(db: &mut PgConnection, call: &CallInfo, now: i64) -> Result<bool> {
        let meeting = store::of_call(db, &call.id).await?;
        Ok(meeting.is_some_and(|meeting| meeting.runs(now)))
    }
}
