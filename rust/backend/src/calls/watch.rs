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

/// What a watch says about someone who wants to be in a call. An error refuses
/// them, whatever other watches say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// The watch doesn't decide about this call or this person.
    NoOpinion,
    /// They may be in it. A call without a channel needs this from at least one
    /// watch. In a channel it adds nothing, because the channel decides.
    Admitted,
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

    /// Whether someone may be in this call. Asked when they enter, for every
    /// grant, and again whenever access changes. Whoever is refused then, or no
    /// longer admitted to a call without a channel, is put out. Admit only for
    /// calls that are yours.
    fn admit(
        db: &mut PgConnection,
        call: &CallInfo,
        user: &Id,
        now: i64,
    ) -> impl Future<Output = Result<Admission>> + Send {
        let _ = (db, call, user, now);
        async { Ok(Admission::NoOpinion) }
    }

    /// The same for someone without an account. Without an `Admitted`, a guest is
    /// in no call at all. `guest` is their session.
    fn admit_guest(
        db: &mut PgConnection,
        call: &CallInfo,
        guest: &Id,
        now: i64,
    ) -> impl Future<Output = Result<Admission>> + Send {
        let _ = (db, call, guest, now);
        async { Ok(Admission::NoOpinion) }
    }

    /// Whether this member runs the call. Hosts may end it, and silence and remove
    /// people in it who aren't administrators.
    fn hosts(
        db: &mut PgConnection,
        call: &CallInfo,
        user: &Id,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send {
        let _ = (db, call, user, now);
        async { Ok(false) }
    }

    /// Whom to ask about this call, besides those who are in it. By default nobody.
    fn leads(
        db: &mut PgConnection,
        call: &CallInfo,
        now: i64,
    ) -> impl Future<Output = Result<Vec<Id>>> + Send {
        let _ = (db, call, now);
        async { Ok(Vec::new()) }
    }

    /// Whether the call goes on although only one person is in it. One watch that
    /// says so is enough, and by default none does.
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
type AdmitFn = for<'a> fn(&'a mut PgConnection, &'a CallInfo, &'a Id, i64) -> Boxed<'a, Admission>;
type HostsFn = for<'a> fn(&'a mut PgConnection, &'a CallInfo, &'a Id, i64) -> Boxed<'a, bool>;
type LeadsFn = for<'a> fn(&'a mut PgConnection, &'a CallInfo, i64) -> Boxed<'a, Vec<Id>>;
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
) -> Boxed<'a, Admission> {
    Box::pin(W::admit(db, call, user, now))
}
fn admit_guest<'a, W: CallWatch>(
    db: &'a mut PgConnection,
    call: &'a CallInfo,
    guest: &'a Id,
    now: i64,
) -> Boxed<'a, Admission> {
    Box::pin(W::admit_guest(db, call, guest, now))
}
fn hosts<'a, W: CallWatch>(
    db: &'a mut PgConnection,
    call: &'a CallInfo,
    user: &'a Id,
    now: i64,
) -> Boxed<'a, bool> {
    Box::pin(W::hosts(db, call, user, now))
}
fn leads<'a, W: CallWatch>(
    db: &'a mut PgConnection,
    call: &'a CallInfo,
    now: i64,
) -> Boxed<'a, Vec<Id>> {
    Box::pin(W::leads(db, call, now))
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
    admit_guest: AdmitFn,
    hosts: HostsFn,
    leads: LeadsFn,
    holds_open: HoldsFn,
}

impl WatchEntry {
    pub fn new<W: CallWatch>() -> Self {
        Self {
            moment: moment::<W>,
            admit: admit::<W>,
            admit_guest: admit_guest::<W>,
            hosts: hosts::<W>,
            leads: leads::<W>,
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

/// An error unless this person may be in the call, as far as watches decide it.
pub(super) async fn admitted(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    user: &Id,
    now: i64,
) -> Result<()> {
    let info = call.info();
    // A channel has already said who may be in its call. Without one, somebody
    // has to say it, and silence isn't a yes.
    let mut admitted = call.channel.is_some();
    for watch in &state.registry().call_watches {
        admitted |= (watch.admit)(db, &info, user, now).await? == Admission::Admitted;
    }
    match admitted {
        true => Ok(()),
        false => Err(Error::not_found()),
    }
}

pub(super) async fn guest_admitted(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    guest: &Id,
    now: i64,
) -> Result<()> {
    let info = call.info();
    let mut admitted = false;
    for watch in &state.registry().call_watches {
        admitted |= (watch.admit_guest)(db, &info, guest, now).await? == Admission::Admitted;
    }
    match admitted {
        true => Ok(()),
        false => Err(Error::not_found()),
    }
}

pub(super) async fn hosted(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    user: &Id,
    now: i64,
) -> Result<bool> {
    let info = call.info();
    for watch in &state.registry().call_watches {
        if (watch.hosts)(db, &info, user, now).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) async fn led_by(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    now: i64,
) -> Result<Vec<Id>> {
    let info = call.info();
    let mut leads = Vec::new();
    for watch in &state.registry().call_watches {
        leads.extend((watch.leads)(db, &info, now).await?);
    }
    Ok(leads)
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
