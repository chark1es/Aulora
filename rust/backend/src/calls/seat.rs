//! What people do in a call, and with one that rings them.
//!
//! Whoever holds a seat may use it. Nothing about access is asked again here,
//! because a change that takes it away ends the seat in the same transaction.
use super::{
    store::{self, Leaving, Row, Seat},
    watch,
};
use crate::{Ctx, Error, Handle, Result, access, limit};
use aulora_api::{
    Id,
    calls::{
        CallStatus, DeclineCall, EndCall, EndedBecause, LeaveCall, ReportConnected,
        STAYS_PER_MINUTE, SeatState, SetDecodes, SetMedia, ShareScreen, ShareState, StayInCall,
        VideoCodec,
    },
};
use serde_json::json;

/// A Stay that moves the end by less than this does nothing, as in 1.x.
const SMALLEST_STAY_MS: i64 = 3_000;
/// Reports that come faster than this aren't written.
const REPORT_MS: i64 = 20_000;

/// Locks the call and finds the seat that the request speaks for, or says what
/// became of it.
async fn hold(ctx: &mut Ctx, call: &Id, generation: i64) -> Result<Result<(Row, Seat), SeatState>> {
    let (user, session) = {
        let caller = ctx.caller()?;
        (caller.user.clone(), caller.session.to_string())
    };
    hold_as(ctx, &user, Some(session), call, generation).await
}

/// The same for whoever this is. A guest has no session of an account.
pub(super) async fn hold_as(
    ctx: &mut Ctx,
    user: &Id,
    session: Option<String>,
    call: &Id,
    generation: i64,
) -> Result<Result<(Row, Seat), SeatState>> {
    let row = store::lock(ctx.db(), call).await?;
    let Some(row) = row.filter(|row| !row.over()) else {
        return Ok(Err(SeatState::Gone));
    };
    let seat = store::seat_of(ctx.db(), user).await?;
    Ok(match seat.filter(|seat| seat.call == *call) {
        None => Err(SeatState::Gone),
        Some(seat) if seat.generation == generation && seat.session == session => Ok((row, seat)),
        Some(_) => Err(SeatState::Taken),
    })
}

impl Handle for LeaveCall {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        if let Ok((mut call, seat)) = hold(ctx, &self.call, self.generation).await? {
            store::vacate(ctx, &mut call, &seat, Leaving::Free).await?;
            store::settle(ctx, &mut call).await?;
            store::save(ctx, &mut call).await?;
        }
        Ok(())
    }
}

impl Handle for DeclineCall {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        let call = store::lock(ctx.db(), &self.call).await?;
        let Some(mut call) = call.filter(|call| call.status == CallStatus::Ringing) else {
            return Ok(());
        };
        if !store::stop_ringing(ctx, &call, &user, "declined").await? {
            return Ok(());
        }
        store::settle(ctx, &mut call).await?;
        store::save(ctx, &mut call).await
    }
}

impl Handle for EndCall {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        let (_, member) = store::reach(ctx, &self.call).await?;
        let call = store::lock(ctx.db(), &self.call).await?;
        let Some(mut call) = call.filter(|call| !call.over()) else {
            return Ok(());
        };
        let seat = store::seat_of(ctx.db(), &user).await?;
        let own = call.initiator == user || seat.is_some_and(|seat| seat.call == call.id);
        if !own
            && !member.permissions.ends_calls()
            && !watch::hosted(&state, ctx.db(), &call, &user, now).await?
        {
            return Err(Error::denied());
        }
        store::end(ctx, &mut call, EndedBecause::Finished).await?;
        store::save(ctx, &mut call).await?;
        if !own {
            let channel = json!({"channel": call.channel});
            access::audit(ctx, "call.end", Some(&call.id), channel).await?;
        }
        Ok(())
    }
}

impl Handle for StayInCall {
    async fn run(self, ctx: &mut Ctx) -> Result<SeatState> {
        let mut call = match hold(ctx, &self.call, self.generation).await? {
            Ok((call, _)) => call,
            Err(state) => return Ok(state),
        };
        if store::is_over(ctx, &mut call).await? {
            return Ok(SeatState::Gone);
        }
        let Some((_, before)) = call.alone else {
            return Ok(SeatState::Held);
        };
        store::count_down(ctx, &mut call).await?;
        if call
            .alone
            .is_some_and(|(_, after)| after - before < SMALLEST_STAY_MS)
        {
            return Ok(SeatState::Held);
        }
        let (now, key) = (ctx.now, format!("calls.stay:{}", ctx.user()?));
        let (burst, rate) = (STAYS_PER_MINUTE, STAYS_PER_MINUTE);
        limit::take(ctx.db(), now, &key, burst, rate).await?;
        store::save(ctx, &mut call).await?;
        Ok(SeatState::Held)
    }
}

impl Handle for ReportConnected {
    async fn run(self, ctx: &mut Ctx) -> Result<SeatState> {
        match hold(ctx, &self.call, self.generation).await? {
            Ok((call, seat)) => connected(ctx, &call, seat).await?,
            Err(state) => return Ok(state),
        }
        Ok(SeatState::Held)
    }
}

/// Notes that this seat's app reaches LiveKit, if anyone asked.
pub(super) async fn connected(ctx: &mut Ctx, call: &Row, seat: Seat) -> Result<()> {
    let now = ctx.now;
    if call.asked.is_none() || seat.reported_at.is_some_and(|at| now - at < REPORT_MS) {
        return Ok(());
    }
    let seat = Seat {
        reported_at: Some(now),
        ..seat
    };
    store::put_seat(ctx.db(), &seat).await
}

impl Handle for SetMedia {
    async fn run(self, ctx: &mut Ctx) -> Result<SeatState> {
        match hold(ctx, &self.call, self.generation).await? {
            Ok((call, seat)) => apply(ctx, call, seat, &self).await?,
            Err(state) => return Ok(state),
        }
        Ok(SeatState::Held)
    }
}

impl Handle for ShareScreen {
    async fn run(self, ctx: &mut Ctx) -> Result<ShareState> {
        let (mut call, mut seat) = match hold(ctx, &self.call, self.generation).await? {
            Ok(held) => held,
            Err(SeatState::Taken) => return Ok(ShareState::Taken),
            Err(_) => return Ok(ShareState::Gone),
        };
        let is_known = seat.share.as_ref() == Some(&self.share);
        let runs = is_known && call.sharer.as_ref() == Some(&seat.user);
        if self.on == runs || (self.on && is_known) {
            return Ok(if runs {
                ShareState::Shares
            } else {
                ShareState::Over
            });
        }
        if self.on {
            if !seat.rights.share {
                return Err(Error::denied());
            }
            sqlx::query("UPDATE call_seats SET sharing = false WHERE call_id = $1")
                .bind(call.id.as_str())
                .execute(ctx.db())
                .await?;
            call.sharer = Some(seat.user.clone());
            seat.share = Some(self.share);
        } else {
            call.sharer = None;
        }
        seat.media.sharing = self.on;
        store::put_seat(ctx.db(), &seat).await?;
        store::save(ctx, &mut call).await?;
        Ok(if self.on {
            ShareState::Shares
        } else {
            ShareState::Over
        })
    }
}

impl Handle for SetDecodes {
    async fn run(self, ctx: &mut Ctx) -> Result<SeatState> {
        let (mut call, seat) = match hold(ctx, &self.call, self.generation).await? {
            Ok(held) => held,
            Err(state) => return Ok(state),
        };
        // As they are stored, so that the same list in another order is the same.
        let mut decodes = VideoCodec::USED.to_vec();
        decodes.retain(|codec| self.decodes.contains(codec));
        if decodes != seat.decodes {
            let seat = Seat { decodes, ..seat };
            store::put_seat(ctx.db(), &seat).await?;
            store::save(ctx, &mut call).await?;
        }
        Ok(SeatState::Held)
    }
}

/// Changes what a seat says about its own media.
pub(super) async fn apply(
    ctx: &mut Ctx,
    mut call: Row,
    seat: Seat,
    wanted: &SetMedia,
) -> Result<()> {
    for (wanted, allowed) in [
        (wanted.muted == Some(false), seat.rights.speak),
        (wanted.camera == Some(true), seat.rights.camera),
    ] {
        if wanted && !allowed {
            return Err(Error::denied());
        }
    }
    let mut next = seat.clone();
    next.media.muted = wanted.muted.unwrap_or(seat.media.muted);
    next.media.deafened = wanted.deafened.unwrap_or(seat.media.deafened);
    next.media.camera = wanted.camera.unwrap_or(seat.media.camera);
    if next == seat {
        return Ok(());
    }
    store::put_seat(ctx.db(), &next).await?;
    store::save(ctx, &mut call).await
}
