//! Keeps LiveKit and the database in line. The database says who may be in a
//! room, and LiveKit who is there.
//!
//! Everything that LiveKit has to do goes through [`check`]. It reads both
//! sides as they are now, so it doesn't matter why it runs, how often or how
//! late.
use super::{
    livekit::LiveKit,
    moderate, room_name, rooms_prefix,
    store::{self, Leaving, Row},
};
use crate::{Ctx, Error, Job, Result, Run, State, stored_id};
use aulora_api::{Id, calls::EndedBecause};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, time::Duration};

/// How long a seat stays after LiveKit has lost it. Clients try to come back for
/// a minute.
const MISSING_MS: i64 = 75_000;
/// If LiveKit hasn't answered for this long, the apps are asked.
const ASK_MS: i64 = 60_000;
/// The time in which at least one of them has to say that it is connected.
const ANSWER_MS: i64 = 4 * 60 * 1000;
/// An app says so every minute. Later than this, it counts as gone.
const REPORTED_MS: i64 = 150_000;
/// If LiveKit hasn't put someone out for this long who may no longer listen, the
/// others go to a new room.
const BARRED_MS: i64 = 30_000;
/// Ended calls stay for clients that were away for a moment, as in 1.x.
const KEEP_MS: i64 = 5 * 60 * 1000;
/// By then every token of an evicted seat has run out.
const EVICTED_MS: i64 = 12 * 60 * 1000;
/// Someone who is still there this long after LiveKit confirmed that they are
/// out has come back with an old token.
const CONFIRMED_MS: i64 = 3_000;
/// The time in which people move to a new room before the old one closes.
const MOVE_MS: i64 = 15_000;

/// Looks at one room.
#[derive(Serialize, Deserialize)]
pub(super) struct Room {
    room: String,
}

impl Room {
    pub async fn look(ctx: &mut Ctx, room: &str, at: i64) -> Result<()> {
        let job = Self { room: room.into() };
        ctx.enqueue(&job, Some(room), at).await
    }

    /// Looks now, unless this is an old room that people are just moving out of.
    /// It closes when that is planned.
    pub async fn hint(ctx: &mut Ctx, room: &str) -> Result<()> {
        let now = ctx.now;
        let planned: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = $1 AND key = $2 AND run_at > $3
                AND state = 'queued' AND attempts = 0)
             AND NOT EXISTS (SELECT 1 FROM calls WHERE room = $2 AND status <> 'ended')",
        )
        .bind(Self::KIND)
        .bind(room)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        if planned {
            return Ok(());
        }
        Self::look(ctx, room, now).await
    }
}

impl Job for Room {
    const KIND: &'static str = "calls.room";
    const LANE: crate::Lane = crate::Lane::Calls;

    async fn run(self, run: &Run) -> Result<()> {
        check(&run.state, &self.room).await
    }
}

/// Comes back to a call when its ringing or its countdown is over.
#[derive(Serialize, Deserialize)]
pub(super) struct Deadline {
    pub call: Id,
}

impl Job for Deadline {
    const KIND: &'static str = "calls.deadline";
    const LANE: crate::Lane = crate::Lane::Calls;

    async fn run(self, run: &Run) -> Result<()> {
        tend(&run.state, &self.call).await
    }
}

/// Applies every rule to one call again. Usually nothing changes.
async fn tend(state: &State, id: &Id) -> Result<()> {
    // Not `Run::begin`: commands lock a call and then its jobs, and that would
    // be the other way round. Doing this twice is harmless.
    let mut ctx = Ctx::begin(state, None).await?;
    let call = store::lock(ctx.db(), id).await?;
    let Some(mut call) = call.filter(|call| !call.over()) else {
        return Ok(());
    };
    let before = call.clone();
    let changed = moderate::recheck(&mut ctx, &mut call, None).await?;
    store::settle(&mut ctx, &mut call).await?;
    if !call.over() && is_overheard(&mut ctx, &call).await? {
        // LiveKit doesn't put them out, but the others can leave them behind.
        move_on(&mut ctx, &mut call).await?;
    }
    if changed || call != before {
        store::save(&mut ctx, &mut call).await?;
    } else {
        store::remind(&mut ctx, &call).await?;
    }
    ctx.commit().await
}

/// Whether someone who may no longer listen should have been put out of this call's room
/// long ago. It doesn't matter why LiveKit hasn't done it, or whether it answers anything
/// else.
async fn is_overheard(ctx: &mut Ctx, call: &Row) -> Result<bool> {
    let before = ctx.now - BARRED_MS;
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM call_evictions
         WHERE room = $1 AND barred AND done_at IS NULL AND at <= $2)",
    )
    .bind(&call.room)
    .bind(before)
    .fetch_one(ctx.db())
    .await?)
}

/// Puts out every seat of this room that has ended.
async fn put_out(state: &State, livekit: &LiveKit, room: &str) -> Result<()> {
    let open = sqlx::query_as::<_, (String, i64)>(
        "SELECT identity, at FROM call_evictions WHERE room = $1 AND done_at IS NULL ORDER BY at",
    )
    .bind(room)
    .fetch_all(state.pool())
    .await?;
    let mut failed = None;
    for (identity, at) in open {
        // One that LiveKit can't handle must not keep the others in.
        if let Err(e) = livekit.remove(room, &identity, state.now()).await {
            failed = Some(e);
            continue;
        }
        // Not if it was asked for again in the meantime.
        sqlx::query(
            "UPDATE call_evictions SET done_at = $4, confirmed_at = coalesce(confirmed_at, $4)
             WHERE room = $1 AND identity = $2 AND at = $3",
        )
        .bind(room)
        .bind(&identity)
        .bind(at)
        .bind(state.now())
        .execute(state.pool())
        .await?;
    }
    failed.map_or(Ok(()), Err)
}

async fn live_in(state: &State, room: &str) -> Result<Option<Id>> {
    let id: Option<String> =
        sqlx::query_scalar("SELECT id FROM calls WHERE room = $1 AND status <> 'ended'")
            .bind(room)
            .fetch_optional(state.pool())
            .await?;
    id.map(stored_id).transpose()
}

/// Brings LiveKit's room in line with the database, and frees the seats of
/// people who are no longer there.
async fn check(state: &State, room: &str) -> Result<()> {
    let Some(livekit) = LiveKit::of(state) else {
        return Ok(());
    };
    // One who can't be put out keeps nobody from being looked at, and no old room open. The
    // failure still counts at the end, so that this is tried again.
    let put = put_out(state, &livekit, room).await;
    // A call never comes back to a room, so an old one can always be closed.
    let Some(call) = live_in(state, room).await? else {
        livekit.close(room, state.now()).await?;
        return put;
    };
    let at = state.now();
    let present: Vec<_> = livekit
        .present(room, at)
        .await?
        .into_iter()
        .filter(|someone| someone.counts())
        .collect();
    let mut found = Found::default();
    let mut ctx = Ctx::begin(state, None).await?;
    let row = store::lock(ctx.db(), &call).await?;
    let Some(mut row) = row.filter(|row| !row.over() && row.room == room) else {
        return put;
    };
    let seats = store::seats(ctx.db(), &[&call]).await?;
    for someone in &present {
        let seat = seats
            .iter()
            .find(|seat| seat.identity() == someone.identity);
        match seat {
            Some(seat)
                if someone.has(seat.rights) && seat.renew_at.is_none_or(|renew| renew > at) => {}
            Some(seat) => found.wrong.push(seat.clone()),
            None => found.strangers.push(someone.identity.clone()),
        }
    }
    let mut changed = false;
    for seat in &seats {
        let name = seat.identity();
        let here = present.iter().any(|someone| someone.identity == name);
        let missing_since = match seat.missing_since {
            _ if here => None,
            Some(since) if at - since >= MISSING_MS => {
                store::vacate(&mut ctx, &mut row, seat, Leaving::Free).await?;
                changed = true;
                continue;
            }
            Some(since) => Some(since),
            None => Some(at),
        };
        if missing_since != seat.missing_since {
            let seat = store::Seat {
                missing_since,
                ..seat.clone()
            };
            store::put_seat(ctx.db(), &seat).await?;
        }
    }
    if show_out(&mut ctx, &mut row, &found.strangers, at).await? {
        changed = true;
    }
    sqlx::query("UPDATE calls SET checked_at = greatest(checked_at, $2) WHERE id = $1")
        .bind(call.as_str())
        .bind(at)
        .execute(ctx.db())
        .await?;
    // It answers again, so the apps don't have to.
    changed |= row.asked.take().is_some();
    if changed {
        store::settle(&mut ctx, &mut row).await?;
        store::save(&mut ctx, &mut row).await?;
    }
    let renewals = seats.iter().filter_map(|seat| seat.renew_at);
    if let Some(next) = renewals.filter(|renew| *renew > at).min() {
        let room = row.room.clone();
        Room::look(&mut ctx, &room, next).await?;
    }
    ctx.commit().await?;
    for seat in found.wrong {
        let name = seat.identity();
        livekit
            .permit(room, &name, seat.rights, state.now())
            .await?;
        // Only now, so that a failure is repeated.
        sqlx::query(
            "UPDATE call_seats SET renew_at = NULL
             WHERE call_id = $1 AND generation = $2 AND renew_at <= $3",
        )
        .bind(call.as_str())
        .bind(seat.generation)
        .bind(at)
        .execute(state.pool())
        .await?;
    }
    if found.strangers.is_empty() {
        return put;
    }
    put_out(state, &livekit, room).await
}

#[derive(Default)]
struct Found {
    /// In the room, but LiveKit lets them send something else, or still takes
    /// tokens that do.
    wrong: Vec<store::Seat>,
    /// In the room without a seat.
    strangers: Vec<String>,
}

/// Evicts people without a seat. If one of them was already out, this LiveKit
/// doesn't refuse old tokens. Then everyone else moves to a new room, for which
/// they have none. Returns whether they do.
async fn show_out(ctx: &mut Ctx, call: &mut Row, strangers: &[String], at: i64) -> Result<bool> {
    if strangers.is_empty() {
        return Ok(false);
    }
    let returned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM call_evictions
         WHERE room = $1 AND identity = ANY($2) AND confirmed_at <= $3)",
    )
    .bind(&call.room)
    .bind(strangers)
    .bind(at - CONFIRMED_MS)
    .fetch_one(ctx.db())
    .await?;
    let old = call.room.clone();
    for identity in strangers {
        store::note_eviction(ctx, &old, identity, Leaving::Barred).await?;
    }
    if !returned {
        // Look again whether that worked.
        let soon = ctx.now + CONFIRMED_MS + 1_000;
        Room::look(ctx, &old, soon).await?;
        return Ok(false);
    }
    eprintln!("LiveKit let someone back into a call with an old token; is token_revocation on?");
    move_on(ctx, call).await?;
    Ok(true)
}

/// Gives the call a new room. Everyone with a seat gets a grant for it, and
/// nobody else ever had one. The old room closes a moment later.
async fn move_on(ctx: &mut Ctx, call: &mut Row) -> Result<()> {
    let (now, old) = (ctx.now, call.room.clone());
    call.room_generation += 1;
    call.room = room_name(ctx.db(), &call.id, call.room_generation).await?;
    sqlx::query("UPDATE call_seats SET missing_since = $2 WHERE call_id = $1")
        .bind(call.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    Room::look(ctx, &old, now + MOVE_MS).await
}

/// Finds what got lost: a missed job, a room that nobody closed, a call whose
/// people are gone.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "calls.sweep";
    const LANE: crate::Lane = crate::Lane::Calls;
    const EVERY: Option<Duration> = Some(Duration::from_secs(30));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        for call in live(state).await? {
            // One broken call must not stop the others.
            if let Err(e) = tend(state, &call.id).await {
                drop(e.into_failure());
            }
        }
        prune(state).await?;
        let listed = match LiveKit::of(state) {
            Some(livekit) => livekit.rooms(state.now()).await,
            None => Err(Error::not_found()),
        };
        // Not an error of this job: after its last try it would never run again.
        match listed {
            Ok(rooms) => look_at_all(state, rooms).await,
            Err(e) => {
                if matches!(e, Error::Internal(_)) {
                    drop(e.into_failure());
                }
                for call in live(state).await? {
                    if let Err(e) = outlast(state, &call.id).await {
                        drop(e.into_failure());
                    }
                }
                Ok(())
            }
        }
    }
}

async fn live(state: &State) -> Result<Vec<Row>> {
    let mut db = state.pool().acquire().await?;
    store::live(&mut db).await
}

async fn prune(state: &State) -> Result<()> {
    let now = state.now();
    for (sql, before) in [
        ("DELETE FROM calls WHERE ended_at < $1", now - KEEP_MS),
        // Someone who was never put out can still be there, whatever their token says.
        (
            "DELETE FROM call_evictions e WHERE at < $1 AND (done_at IS NOT NULL OR NOT EXISTS (
                SELECT 1 FROM calls c WHERE c.room = e.room AND c.status <> 'ended'))",
            now - EVICTED_MS,
        ),
    ] {
        sqlx::query(sql).bind(before).execute(state.pool()).await?;
    }
    Ok(())
}

/// Checks each live call, each open eviction, and each room of ours that LiveKit
/// has and shouldn't.
async fn look_at_all(state: &State, listed: Vec<String>) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let ours = rooms_prefix(ctx.db()).await?;
    let mut rooms: BTreeSet<String> = listed
        .into_iter()
        .filter(|room| room.starts_with(&ours))
        .collect();
    let known: Vec<String> = sqlx::query_scalar(
        "SELECT room FROM calls WHERE status <> 'ended'
         UNION SELECT room FROM call_evictions WHERE done_at IS NULL",
    )
    .fetch_all(ctx.db())
    .await?;
    rooms.extend(known);
    for room in rooms {
        Room::hint(&mut ctx, &room).await?;
    }
    ctx.commit().await
}

/// Decides about a call while this server can't reach LiveKit. The apps have
/// connections of their own, so they are asked whether media still flows. Whoever
/// doesn't answer is gone, and if nobody does, so is the call.
async fn outlast(state: &State, id: &Id) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let call = store::lock(ctx.db(), id).await?;
    let Some(mut call) = call.filter(|call| !call.over()) else {
        return Ok(());
    };
    let now = ctx.now;
    let (before, mut changed) = (call.clone(), false);
    let checked_at: i64 = sqlx::query_scalar("SELECT checked_at FROM calls WHERE id = $1")
        .bind(id.as_str())
        .fetch_one(ctx.db())
        .await?;
    match call.asked {
        None if now - checked_at >= ASK_MS => call.asked = Some(now),
        Some(since) if now - since >= ANSWER_MS => {
            let seats = store::seats(ctx.db(), &[id]).await?;
            // Whoever has just come had no time to say anything.
            let (here, gone): (Vec<_>, Vec<_>) = seats.into_iter().partition(|seat| {
                let heard = seat.reported_at.max(seat.missing_since);
                heard.is_some_and(|heard| now - heard < REPORTED_MS)
            });
            if here.is_empty() {
                store::end(&mut ctx, &mut call, EndedBecause::Lost).await?;
            } else if !gone.is_empty() {
                for seat in &gone {
                    store::vacate(&mut ctx, &mut call, seat, Leaving::Free).await?;
                }
                store::settle(&mut ctx, &mut call).await?;
                changed = true;
            }
        }
        _ => {}
    }
    if changed || call != before {
        store::save(&mut ctx, &mut call).await?;
    }
    ctx.commit().await
}
