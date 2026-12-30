//! What meetings, guests and transcripts do with calls. They decide who may; this
//! keeps seats, rooms and LiveKit in line.
//!
//! Lock a meeting before its call. Nothing in here locks a meeting.
use super::{
    enter::{self, Arrival, Arriving, Opening},
    grant, moderate, seat,
    store::{self, Leaving},
    stream,
    watch::CallInfo,
};
use crate::{Ctx, Error, Result, State, access};
use aulora_api::{
    Id,
    calls::{Call, CallKind, EndedBecause, Entry, Granted, Relay, SeatState, SetMedia, VideoCodec},
};
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashSet};

/// What is fixed about a call that hasn't ended.
pub(crate) async fn live_call(db: &mut PgConnection, call: &Id) -> Result<Option<CallInfo>> {
    let call = store::find(db, call).await?;
    Ok(call.filter(|call| !call.over()).map(|call| call.info()))
}

/// Which of these calls haven't ended.
pub(crate) async fn live_among(db: &mut PgConnection, calls: &[Id]) -> Result<HashSet<Id>> {
    let rows = store::named(db, calls).await?;
    let live = rows.into_iter().filter(|row| !row.over());
    Ok(live.map(|row| row.id).collect())
}

/// The live call of a channel.
pub(crate) async fn call_in(db: &mut PgConnection, channel: &Id) -> Result<Option<Id>> {
    store::live_in(db, channel).await
}

/// The client that a member enters with.
pub(crate) struct Entering<'a> {
    pub client: &'a Id,
    pub takeover: bool,
    pub decodes: &'a [VideoCodec],
}

/// Takes the caller into a live call, and puts these people out of it once the
/// caller is there. `None` if the call has ended. Check `Connect` with
/// `access::require` first.
pub(crate) async fn enter_call(
    ctx: &mut Ctx,
    call: &Id,
    with: &Entering<'_>,
    displaced: &[Seated],
) -> Result<Option<Entry>> {
    if enter::is_off(ctx, CallKind::Voice).await? {
        return Ok(Some(Entry::Off));
    }
    let mut who = match enter::arrive(ctx, with.client, with.takeover, with.decodes).await? {
        Arrival::Welcome(who) => who,
        Arrival::Elsewhere(entry) => return Ok(Some(entry)),
    };
    // They make room.
    who.room_for += displaced.len();
    let mut entry = enter::join(ctx, call, &who).await?;
    if !displaced.is_empty()
        && let Some(Entry::Joined { call: shown, .. }) = &mut entry
    {
        let row = displace(ctx, call, displaced).await?;
        let (state, now) = (ctx.state.clone(), ctx.now);
        **shown = stream::one(&state, ctx.db(), row, &who.user, now).await?;
    }
    Ok(entry)
}

/// Starts a call with this ID that rings nobody. `None` if the channel has got one
/// in the meantime. Whatever `CallWatch::admit` looks at has to be written before.
pub(crate) async fn open_call(
    ctx: &mut Ctx,
    call: &Id,
    channel: Option<&Id>,
    with: &Entering<'_>,
) -> Result<Option<Entry>> {
    if enter::is_off(ctx, CallKind::Voice).await? {
        return Ok(Some(Entry::Off));
    }
    let who = match enter::arrive(ctx, with.client, with.takeover, with.decodes).await? {
        Arrival::Welcome(who) => who,
        Arrival::Elsewhere(entry) => return Ok(Some(entry)),
    };
    let opening = Opening {
        id: call.clone(),
        channel,
        kind: CallKind::Voice,
        ring: None,
    };
    enter::create(ctx, &opening, &who).await
}

/// Ends a call for everyone, if it is still live.
pub(crate) async fn finish_call(ctx: &mut Ctx, call: &Id) -> Result<()> {
    let row = store::lock(ctx.db(), call).await?;
    let Some(mut row) = row.filter(|row| !row.over()) else {
        return Ok(());
    };
    store::end(ctx, &mut row, EndedBecause::Finished).await?;
    store::save(ctx, &mut row).await
}

/// Counts down for someone who is alone, or stops that, after
/// `CallWatch::holds_open` has another answer.
pub(crate) async fn settle_call(ctx: &mut Ctx, call: &Id) -> Result<()> {
    let row = store::lock(ctx.db(), call).await?;
    let Some(mut row) = row.filter(|row| !row.over()) else {
        return Ok(());
    };
    let before = row.clone();
    let changed = moderate::recheck(ctx, &mut row, None).await?;
    store::settle(ctx, &mut row).await?;
    if changed || row != before {
        store::save(ctx, &mut row).await?;
    }
    Ok(())
}

/// Says in the call that this transcript is being written, or no longer. Leaves
/// another one alone. Returns false if the call has ended. The call stays locked.
pub(crate) async fn set_transcript(
    ctx: &mut Ctx,
    call: &Id,
    transcript: &Id,
    on: bool,
) -> Result<bool> {
    let row = store::lock(ctx.db(), call).await?;
    let Some(mut row) = row.filter(|row| !row.over()) else {
        return Ok(false);
    };
    if on != (row.transcript.as_ref() == Some(transcript)) {
        row.transcript = on.then(|| transcript.clone());
        store::save(ctx, &mut row).await?;
    }
    Ok(true)
}

/// Someone with a seat.
#[derive(Clone, Debug)]
pub(crate) struct Seated {
    /// The account, or a guest's session.
    pub who: Id,
    pub guest: bool,
    /// Higher for whoever came later. Never used twice in one call.
    pub generation: i64,
}

/// Locks a call that this person is about to enter, and the one that they would
/// leave for it, in the order that everyone uses. Until the commit, nobody else
/// comes or goes. Returns who is in it.
pub(crate) async fn hold_call(ctx: &mut Ctx, call: &Id, who: &Id) -> Result<Vec<Seated>> {
    store::person(ctx.db(), who).await?;
    let old = store::seat_of(ctx.db(), who).await?.map(|seat| seat.call);
    let calls: BTreeSet<Id> = old.into_iter().chain([call.clone()]).collect();
    for id in &calls {
        store::lock(ctx.db(), id).await?;
    }
    let seats = store::seats(ctx.db(), &[call]).await?;
    Ok(seats
        .into_iter()
        .map(|seat| Seated {
            guest: seat.is_guest(),
            generation: seat.generation,
            who: seat.user,
        })
        .collect())
}

/// Puts people out because a meeting that they aren't invited to has taken the
/// call over. Their clients learn why.
async fn displace(ctx: &mut Ctx, call: &Id, people: &[Seated]) -> Result<store::Row> {
    let row = store::lock(ctx.db(), call).await?;
    let mut row = row.ok_or_else(Error::not_found)?;
    for seat in store::seats(ctx.db(), &[call]).await? {
        if !people.iter().any(|person| person.who == seat.user) {
            continue;
        }
        if !seat.is_guest() {
            sqlx::query(
                "INSERT INTO call_limits (call_id, user_id, displaced) VALUES ($1, $2, true)
                 ON CONFLICT (call_id, user_id) DO UPDATE SET displaced = true",
            )
            .bind(call.as_str())
            .bind(seat.user.as_str())
            .execute(ctx.db())
            .await?;
        }
        store::vacate(ctx, &mut row, &seat, Leaving::Barred).await?;
    }
    store::settle(ctx, &mut row).await?;
    store::save(ctx, &mut row).await?;
    Ok(row)
}

/// Everyone with a seat, and whether they are a guest.
pub(crate) async fn people_in(db: &mut PgConnection, call: &Id) -> Result<Vec<(Id, bool)>> {
    let seats = store::seats(db, &[call]).await?;
    Ok(seats
        .into_iter()
        .map(|seat| (seat.is_guest(), seat.user))
        .map(|(guest, user)| (user, guest))
        .collect())
}

/// Whether a moderator has put this person out of a call and hasn't let them in again.
pub(crate) async fn is_removed(db: &mut PgConnection, call: &Id, user: &Id) -> Result<bool> {
    let (_, removed) = store::limits(db, call, user).await?;
    Ok(removed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seating {
    Seated,
    Full,
    Ended,
}

/// Gives a guest a seat. `guest` is their session, and `CallWatch::admit_guest`
/// has to admit it already.
pub(crate) async fn seat_guest(
    ctx: &mut Ctx,
    call: &Id,
    guest: &Id,
    client: &Id,
    name: &str,
    decodes: Vec<VideoCodec>,
) -> Result<Seating> {
    let sealed = ctx
        .state
        .keys()
        .seal_string(&stream::guest_context(guest), name)
        .map_err(anyhow::Error::from)?;
    let settings = access::settings(ctx.db()).await?;
    let who = Arriving {
        user: guest.clone(),
        client: client.clone(),
        session: None,
        guest_name: Some(sealed),
        room_for: settings.max_call_participants as usize,
        decodes,
    };
    Ok(match enter::join(ctx, call, &who).await? {
        Some(Entry::Joined { .. }) => Seating::Seated,
        Some(_) => Seating::Full,
        None => Seating::Ended,
    })
}

/// Ends the seat of a guest. With `barred` they may no longer hear the call.
pub(crate) async fn unseat_guest(ctx: &mut Ctx, guest: &Id, barred: bool) -> Result<()> {
    let Some((mut call, seat)) = guest_seat(ctx, guest).await? else {
        return Ok(());
    };
    let leaving = match barred {
        true => Leaving::Barred,
        false => Leaving::Free,
    };
    store::vacate(ctx, &mut call, &seat, leaving).await?;
    store::settle(ctx, &mut call).await?;
    store::save(ctx, &mut call).await
}

/// Locks the call that a guest is in.
async fn guest_seat(ctx: &mut Ctx, guest: &Id) -> Result<Option<(store::Row, store::Seat)>> {
    let Some(seat) = store::seat_of(ctx.db(), guest).await? else {
        return Ok(None);
    };
    if !seat.is_guest() {
        return Ok(None);
    }
    let held = seat::hold_as(ctx, guest, None, &seat.call, seat.generation).await?;
    Ok(held.ok())
}

/// The call as this guest sees it, with accounts in it. Never send it to them as
/// it is. `None` without a seat.
pub(crate) async fn guest_call(
    state: &State,
    db: &mut PgConnection,
    guest: &Id,
    now: i64,
) -> Result<Option<Call>> {
    let seat = store::seat_of(db, guest).await?;
    let Some(seat) = seat.filter(store::Seat::is_guest) else {
        return Ok(None);
    };
    let row = store::find(db, &seat.call)
        .await?
        .ok_or_else(Error::not_found)?;
    stream::one(state, db, row, guest, now).await.map(Some)
}

/// A guest's way into LiveKit. Read `now` before the snapshot of `db`.
pub(crate) async fn guest_grant(
    state: &State,
    db: &mut PgConnection,
    guest: &Id,
    now: i64,
) -> Result<Granted> {
    let seat = store::seat_of(db, guest).await?;
    match seat.filter(store::Seat::is_guest) {
        Some(seat) => grant::grant(state, db, &seat, now).await,
        None => Ok(Granted::Gone),
    }
}

/// As in 1.x, a guest signs in to the relay under a name that isn't an account.
pub(crate) async fn guest_relay(
    state: &State,
    db: &mut PgConnection,
    guest: &Id,
    now: i64,
) -> Result<Option<Relay>> {
    grant::relay_for(state, db, &format!("guest:{guest}"), now).await
}

/// Only the microphone, the speakers and the camera: a guest shares no screen.
pub(crate) async fn guest_media(
    ctx: &mut Ctx,
    guest: &Id,
    muted: Option<bool>,
    deafened: Option<bool>,
    camera: Option<bool>,
) -> Result<SeatState> {
    let Some((call, seat)) = guest_seat(ctx, guest).await? else {
        return Ok(SeatState::Gone);
    };
    let wanted = SetMedia {
        call: call.id.clone(),
        generation: seat.generation,
        muted,
        deafened,
        camera,
    };
    seat::apply(ctx, call, seat, &wanted).await?;
    Ok(SeatState::Held)
}

pub(crate) async fn guest_connected(ctx: &mut Ctx, guest: &Id) -> Result<SeatState> {
    match guest_seat(ctx, guest).await? {
        Some((call, seat)) => {
            seat::connected(ctx, &call, seat).await?;
            Ok(SeatState::Held)
        }
        None => Ok(SeatState::Gone),
    }
}
