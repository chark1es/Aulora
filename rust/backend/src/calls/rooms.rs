//! Keeps LiveKit and the database in line. The database says who may be in a
//! room, and LiveKit who is there.
//!
//! Everything that LiveKit has to do goes through [`check`]. It reads both
//! sides as they are now, so it doesn't matter why it runs, how often or how
//! late.
use super::{
    livekit::LiveKit,
    moderate, room_name, rooms_prefix,
    store::{self, Row},
};
use crate::{Ctx, Error, Job, Result, Run, State, stored_id};
use aulora_api::{
    Id,
    calls::{EndedBecause, Rights, identity, parse_identity},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, time::Duration};

/// How long a seat stays after LiveKit has lost it. Clients try to come back for
/// a minute.
const MISSING_MS: i64 = 75_000;
/// A call ends if LiveKit hasn't answered for this long.
const LOST_MS: i64 = 5 * 60 * 1000;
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

    /// Looks now, unless a look at this room is planned for a moment from now:
    /// people may just be moving out of it.
    pub async fn hint(ctx: &mut Ctx, room: &str) -> Result<()> {
        let now = ctx.now;
        let planned: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = $1 AND key = $2 AND run_at > $3
                AND state = 'queued' AND attempts = 0)",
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
    if changed || call != before {
        store::save(&mut ctx, &mut call).await?;
    } else {
        store::remind(&mut ctx, &call).await?;
    }
    ctx.commit().await
}

async fn end_lost(state: &State, id: &Id) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let call = store::lock(ctx.db(), id).await?;
    let Some(mut call) = call.filter(|call| !call.over()) else {
        return Ok(());
    };
    store::end(&mut ctx, &mut call, EndedBecause::Lost).await?;
    store::save(&mut ctx, &mut call).await?;
    ctx.commit().await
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
    put_out(state, &livekit, room).await?;
    // A call never comes back to a room, so an old one can always be closed.
    let Some(call) = live_in(state, room).await? else {
        return livekit.close(room, state.now()).await;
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
        return Ok(());
    };
    let seats = store::seats(ctx.db(), &[&call]).await?;
    for someone in &present {
        let seat = parse_identity(&someone.identity).and_then(|(user, generation)| {
            seats
                .iter()
                .find(|seat| seat.user == user && seat.generation == generation)
        });
        match seat {
            Some(seat) if someone.has(seat.rights) => {}
            Some(seat) => found.wrong.push((someone.identity.clone(), seat.rights)),
            None => found.strangers.push(someone.identity.clone()),
        }
    }
    let mut changed = false;
    for seat in &seats {
        let name = identity(&seat.user, seat.generation);
        let here = present.iter().any(|someone| someone.identity == name);
        let missing_since = match seat.missing_since {
            _ if here => None,
            Some(since) if at - since >= MISSING_MS => {
                store::vacate(&mut ctx, &mut row, seat).await?;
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
    if changed {
        store::settle(&mut ctx, &mut row).await?;
        store::save(&mut ctx, &mut row).await?;
    }
    ctx.commit().await?;
    for (identity, rights) in found.wrong {
        livekit.permit(room, &identity, rights, state.now()).await?;
    }
    if !found.strangers.is_empty() {
        put_out(state, &livekit, room).await?;
    }
    Ok(())
}

#[derive(Default)]
struct Found {
    /// In the room, but LiveKit lets them send something else.
    wrong: Vec<(String, Rights)>,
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
        store::note_eviction(ctx, &old, identity).await?;
    }
    let now = ctx.now;
    if !returned {
        // Look again whether that worked.
        Room::look(ctx, &old, now + CONFIRMED_MS + 1_000).await?;
        return Ok(false);
    }
    eprintln!("LiveKit let someone back into a call with an old token; is token_revocation on?");
    call.room_generation += 1;
    call.room = room_name(ctx.db(), &call.id, call.room_generation).await?;
    sqlx::query("UPDATE call_seats SET missing_since = $2 WHERE call_id = $1")
        .bind(call.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    Room::look(ctx, &old, now + MOVE_MS).await?;
    Ok(true)
}

/// Finds what got lost: a missed job, a room that nobody closed, a call whose
/// people are gone.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "calls.sweep";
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
                end_unreachable(state).await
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
        ("DELETE FROM call_evictions WHERE at < $1", now - EVICTED_MS),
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

/// Without LiveKit there is no call, whatever the database says.
async fn end_unreachable(state: &State) -> Result<()> {
    let before = state.now() - LOST_MS;
    let lost: Vec<String> =
        sqlx::query_scalar("SELECT id FROM calls WHERE status <> 'ended' AND checked_at < $1")
            .bind(before)
            .fetch_all(state.pool())
            .await?;
    for id in lost {
        end_lost(state, &stored_id(id)?).await?;
    }
    Ok(())
}
