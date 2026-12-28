//! How other features follow calls and have a say in them.
use super::store::Row;
use crate::{Ctx, Error, Result, State};
use aulora_api::{
    Id,
    calls::{CallKind, EndedBecause},
};
use sqlx::PgConnection;
use std::pin::Pin;

/// What never changes about a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallInfo {
    pub id: Id,
    /// `None` for a meeting with a room of its own.
    pub channel: Option<Id>,
    pub kind: CallKind,
    pub initiator: Id,
    pub started_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallMoment {
    /// A call began. Whom it rings comes as `Ringing`.
    Started,
    /// Notify these people now.
    Ringing(Vec<Id>),
    /// Take the notification away again: they answered or declined, somebody
    /// else answered, or the call is over.
    RingStopped(Vec<Id>),
    /// Someone took a seat. Not repeated when they come back to it.
    Joined(Id),
    Left(Id),
    /// `missed` were rung and never came. Those who declined aren't in it.
    Ended {
        because: EndedBecause,
        missed: Vec<Id>,
    },
}

/// Register it with [`Module::watch_calls`](crate::Module::watch_calls).
pub trait CallWatch: Send + Sync + 'static {
    /// Runs in the transaction of the change, so queue a job for anything slow.
    /// An error undoes the change.
    fn moment(
        ctx: &mut Ctx,
        call: &CallInfo,
        moment: &CallMoment,
    ) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, call, moment);
        async { Ok(()) }
    }

    /// Refuses someone who may otherwise be in this call. Asked when they enter,
    /// for every grant, and again whenever access changes. A refusal then puts
    /// them out. A call without a channel is only for whom every watch admits.
    fn admit(
        db: &mut PgConnection,
        call: &CallInfo,
        user: &Id,
        now: i64,
    ) -> impl Future<Output = Result<()>> + Send {
        let _ = (db, call, user, now);
        async { Ok(()) }
    }

    /// Whether the call goes on although only one person is in it.
    fn holds_open(
        db: &mut PgConnection,
        call: &CallInfo,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send {
        let _ = (db, call, now);
        async { Ok(false) }
    }
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
type MomentFn = for<'a> fn(&'a mut Ctx, &'a CallInfo, &'a CallMoment) -> Boxed<'a, ()>;
type AdmitFn = for<'a> fn(&'a mut PgConnection, &'a CallInfo, &'a Id, i64) -> Boxed<'a, ()>;
type HoldsFn = for<'a> fn(&'a mut PgConnection, &'a CallInfo, i64) -> Boxed<'a, bool>;

fn moment<'a, W: CallWatch>(
    ctx: &'a mut Ctx,
    call: &'a CallInfo,
    moment: &'a CallMoment,
) -> Boxed<'a, ()> {
    Box::pin(W::moment(ctx, call, moment))
}
fn admit<'a, W: CallWatch>(
    db: &'a mut PgConnection,
    call: &'a CallInfo,
    user: &'a Id,
    now: i64,
) -> Boxed<'a, ()> {
    Box::pin(W::admit(db, call, user, now))
}
fn holds_open<'a, W: CallWatch>(
    db: &'a mut PgConnection,
    call: &'a CallInfo,
    now: i64,
) -> Boxed<'a, bool> {
    Box::pin(W::holds_open(db, call, now))
}

#[derive(Clone, Copy)]
pub(crate) struct WatchEntry {
    moment: MomentFn,
    admit: AdmitFn,
    holds_open: HoldsFn,
}

impl WatchEntry {
    pub fn new<W: CallWatch>() -> Self {
        Self {
            moment: moment::<W>,
            admit: admit::<W>,
            holds_open: holds_open::<W>,
        }
    }
}

pub(super) async fn tell(ctx: &mut Ctx, call: &Row, moment: CallMoment) -> Result<()> {
    let (state, info) = (ctx.state.clone(), call.info());
    for watch in &state.registry().call_watches {
        (watch.moment)(ctx, &info, &moment).await?;
    }
    Ok(())
}

pub(super) async fn admitted(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    user: &Id,
    now: i64,
) -> Result<()> {
    let (info, watches) = (call.info(), &state.registry().call_watches);
    if call.channel.is_none() && watches.is_empty() {
        // Nobody is there to say who may be in it.
        return Err(Error::not_found());
    }
    for watch in watches {
        (watch.admit)(db, &info, user, now).await?;
    }
    Ok(())
}

pub(super) async fn held_open(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    now: i64,
) -> Result<bool> {
    let info = call.info();
    for watch in &state.registry().call_watches {
        if (watch.holds_open)(db, &info, now).await? {
            return Ok(true);
        }
    }
    Ok(false)
}
