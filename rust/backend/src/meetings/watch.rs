//! How notifications and calendars follow meetings.
use super::store::Row;
use crate::{Ctx, Result};
use aulora_api::Id;
use std::pin::Pin;

/// What others may know about a meeting. The title is content: it isn't in here,
/// so that nobody stores it by accident.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingInfo {
    pub id: Id,
    pub channel: Option<Id>,
    pub created_by: Id,
    pub starts_at: i64,
    pub opens_at: i64,
    pub ends_at: i64,
}

/// `people` are named by hand or through a role, with whoever planned it, and
/// without the account that acts. For a conversation it is everyone in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeetingMoment {
    Planned {
        people: Vec<Id>,
    },
    /// Its time or place in the list of people changed.
    Changed {
        people: Vec<Id>,
    },
    /// The reminder: people can join now, a few minutes before it starts.
    Opened {
        people: Vec<Id>,
    },
    Cancelled {
        people: Vec<Id>,
    },
    /// It is over, so nobody has to be told about it any more.
    Ended,
    /// Someone needs an answer from a host.
    Knocked {
        by: Id,
        hosts: Vec<Id>,
    },
}

/// What a copy in someone's own calendar says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingCopy {
    pub meeting: Id,
    pub title: String,
    pub description: String,
    /// Where to join. It has no secret.
    pub url: String,
    pub starts_at: i64,
    pub ends_at: i64,
    /// An IANA name.
    pub zone: String,
}

/// Register it with [`Module::watch_meetings`](crate::Module::watch_meetings).
/// Everything runs in the transaction of the change, and an error undoes it.
pub trait MeetingWatch: Send + Sync + 'static {
    fn moment(
        ctx: &mut Ctx,
        meeting: &MeetingInfo,
        moment: &MeetingMoment,
    ) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, meeting, moment);
        async { Ok(()) }
    }

    /// Creates or changes the copy in this person's calendar. Returns whether they
    /// have one that Aulora may write to.
    fn copy(
        ctx: &mut Ctx,
        user: &Id,
        copy: &MeetingCopy,
    ) -> impl Future<Output = Result<bool>> + Send {
        let _ = (ctx, user, copy);
        async { Ok(false) }
    }

    /// Removes the copy of this person, or of everyone.
    fn drop_copy(
        ctx: &mut Ctx,
        meeting: &Id,
        user: Option<&Id>,
    ) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, meeting, user);
        async { Ok(()) }
    }
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
type MomentFn = for<'a> fn(&'a mut Ctx, &'a MeetingInfo, &'a MeetingMoment) -> Boxed<'a, ()>;
type CopyFn = for<'a> fn(&'a mut Ctx, &'a Id, &'a MeetingCopy) -> Boxed<'a, bool>;
type DropFn = for<'a> fn(&'a mut Ctx, &'a Id, Option<&'a Id>) -> Boxed<'a, ()>;

fn moment<'a, W: MeetingWatch>(
    ctx: &'a mut Ctx,
    meeting: &'a MeetingInfo,
    moment: &'a MeetingMoment,
) -> Boxed<'a, ()> {
    Box::pin(W::moment(ctx, meeting, moment))
}
fn copy<'a, W: MeetingWatch>(
    ctx: &'a mut Ctx,
    user: &'a Id,
    copy: &'a MeetingCopy,
) -> Boxed<'a, bool> {
    Box::pin(W::copy(ctx, user, copy))
}
fn drop_copy<'a, W: MeetingWatch>(
    ctx: &'a mut Ctx,
    meeting: &'a Id,
    user: Option<&'a Id>,
) -> Boxed<'a, ()> {
    Box::pin(W::drop_copy(ctx, meeting, user))
}

#[derive(Clone, Copy)]
pub(crate) struct WatchEntry {
    moment: MomentFn,
    copy: CopyFn,
    drop_copy: DropFn,
}

impl WatchEntry {
    pub fn new<W: MeetingWatch>() -> Self {
        Self {
            moment: moment::<W>,
            copy: copy::<W>,
            drop_copy: drop_copy::<W>,
        }
    }
}

pub(super) async fn tell(ctx: &mut Ctx, meeting: &Row, moment: MeetingMoment) -> Result<()> {
    let (state, info) = (ctx.state.clone(), meeting.info());
    for watch in &state.registry().meeting_watches {
        (watch.moment)(ctx, &info, &moment).await?;
    }
    Ok(())
}

pub(super) async fn put_copy(ctx: &mut Ctx, user: &Id, copy: &MeetingCopy) -> Result<bool> {
    let state = ctx.state.clone();
    let mut kept = false;
    for watch in &state.registry().meeting_watches {
        kept |= (watch.copy)(ctx, user, copy).await?;
    }
    Ok(kept)
}

pub(super) async fn take_copy(ctx: &mut Ctx, meeting: &Id, user: Option<&Id>) -> Result<()> {
    let state = ctx.state.clone();
    for watch in &state.registry().meeting_watches {
        (watch.drop_copy)(ctx, meeting, user).await?;
    }
    Ok(())
}
