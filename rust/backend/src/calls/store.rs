//! The rows, and the rules that keep them in line with each other.
//!
//! **Locks.** Policy first if a command needs it, then [`person`], then calls in
//! the order of their IDs. Whoever holds a call's row decides everything about
//! its seats and rings. Change the [`Row`] and [`save`] it at the end.
use super::{
    CALLS, livekit,
    rooms::{Deadline, Room},
    watch::{self, CallInfo, CallMoment},
};
use crate::{
    Ctx, Error, Result, State,
    access::{self, Permission, Scope},
    administration, stored_id,
};
use aulora_api::{
    Code, Id,
    access::Settings,
    calls::{CallKind, CallStatus, EndedBecause, Media, RING_MS, Rights, identity},
};
use serde_json::json;
use sqlx::PgConnection;

/// With each change of rights LiveKit revokes the tokens that are older than a
/// minute. Told once more after this time, it refuses all from before a change.
const RENEW_MS: i64 = 62_000;
/// How long a person may be alone in a call, as in 1.x.
const ALONE_SECONDS: i64 = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub id: Id,
    pub channel: Option<Id>,
    pub kind: CallKind,
    pub status: CallStatus,
    pub initiator: Id,
    pub started_at: i64,
    pub version: i64,
    pub room: String,
    pub room_generation: i64,
    pub last_seat: i64,
    pub sharer: Option<Id>,
    /// Since when one person is alone in it, and when that ends the call.
    pub alone: Option<(i64, i64)>,
    pub ended: Option<(i64, EndedBecause)>,
    /// Since when the apps are asked whether they are still connected.
    pub asked: Option<i64>,
}

type RawRow = (
    String,
    Option<String>,
    String,
    String,
    String,
    i64,
    i64,
    String,
    i64,
    i64,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<i64>,
);

const ROW: &str = "SELECT id, channel_id, kind, status, initiator, started_at, version, room,
    room_generation, last_seat, sharer, alone_since, alone_deadline, ended_at, ended_because,
    asked_at
    FROM calls";

fn unknown(what: &str) -> Error {
    Error::Internal(anyhow::anyhow!("a stored {what} is unknown"))
}

pub(super) fn kind_name(kind: CallKind) -> &'static str {
    match kind {
        CallKind::Voice => "voice",
        CallKind::Video => "video",
    }
}

fn status_name(status: CallStatus) -> &'static str {
    match status {
        CallStatus::Ringing => "ringing",
        CallStatus::Active => "active",
        CallStatus::Ended => "ended",
    }
}

fn reason_name(because: EndedBecause) -> &'static str {
    match because {
        EndedBecause::Finished => "finished",
        EndedBecause::Alone => "alone",
        EndedBecause::Unanswered => "unanswered",
        EndedBecause::Lost => "lost",
    }
}

fn row(raw: RawRow) -> Result<Row> {
    let (
        id,
        channel,
        kind,
        status,
        initiator,
        started_at,
        version,
        room,
        room_generation,
        last_seat,
        sharer,
        alone_since,
        alone_deadline,
        ended_at,
        ended_because,
        asked,
    ) = raw;
    let because = match ended_because.as_deref() {
        None => None,
        Some("finished") => Some(EndedBecause::Finished),
        Some("alone") => Some(EndedBecause::Alone),
        Some("unanswered") => Some(EndedBecause::Unanswered),
        Some("lost") => Some(EndedBecause::Lost),
        Some(_) => return Err(unknown("reason")),
    };
    Ok(Row {
        id: stored_id(id)?,
        channel: channel.map(stored_id).transpose()?,
        kind: match kind.as_str() {
            "voice" => CallKind::Voice,
            "video" => CallKind::Video,
            _ => return Err(unknown("kind of call")),
        },
        status: match status.as_str() {
            "ringing" => CallStatus::Ringing,
            "active" => CallStatus::Active,
            "ended" => CallStatus::Ended,
            _ => return Err(unknown("state of a call")),
        },
        initiator: stored_id(initiator)?,
        started_at,
        version,
        room,
        room_generation,
        last_seat,
        sharer: sharer.map(stored_id).transpose()?,
        alone: alone_since.zip(alone_deadline),
        ended: ended_at.zip(because),
        asked,
    })
}

impl Row {
    pub fn info(&self) -> CallInfo {
        CallInfo {
            id: self.id.clone(),
            channel: self.channel.clone(),
            kind: self.kind,
            initiator: self.initiator.clone(),
            started_at: self.started_at,
        }
    }
    pub fn scope(&self) -> Scope {
        match &self.channel {
            Some(id) => Scope::Channel(id.clone()),
            None => Scope::Workspace,
        }
    }
    pub fn over(&self) -> bool {
        self.status == CallStatus::Ended
    }
    /// When something happens to it by itself.
    fn due(&self) -> Option<i64> {
        match self.status {
            CallStatus::Ringing => Some(self.started_at + RING_MS),
            CallStatus::Active => self.alone.map(|(_, deadline)| deadline),
            CallStatus::Ended => None,
        }
    }
}

/// Reads a call without locking it, to learn where it is.
pub(super) async fn find(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    sqlx::query_as::<_, RawRow>(&format!("{ROW} WHERE id = $1"))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?
        .map(row)
        .transpose()
}

pub(super) async fn live(db: &mut PgConnection) -> Result<Vec<Row>> {
    let sql = format!("{ROW} WHERE status <> 'ended' ORDER BY started_at, id");
    let rows = sqlx::query_as::<_, RawRow>(&sql).fetch_all(db).await?;
    rows.into_iter().map(row).collect()
}

pub(super) async fn named(db: &mut PgConnection, ids: &[Id]) -> Result<Vec<Row>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let rows = sqlx::query_as::<_, RawRow>(&format!("{ROW} WHERE id = ANY($1)"))
        .bind(ids)
        .fetch_all(db)
        .await?;
    rows.into_iter().map(row).collect()
}

pub(super) async fn lock(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    sqlx::query_as::<_, RawRow>(&format!("{ROW} WHERE id = $1 FOR UPDATE"))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?
        .map(row)
        .transpose()
}

/// One entry of a person at a time, on whatever device.
pub(super) async fn person(db: &mut PgConnection, user: &Id) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('calls.seat:' || $1, 0))")
        .bind(user.as_str())
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Seat {
    pub call: Id,
    pub user: Id,
    pub client: Id,
    pub session: Option<String>,
    pub generation: i64,
    pub joined_at: i64,
    pub media: Media,
    pub rights: Rights,
    pub missing_since: Option<i64>,
    pub reported_at: Option<i64>,
    pub renew_at: Option<i64>,
}

type RawSeat = (
    String,
    String,
    String,
    Option<String>,
    i64,
    i64,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

const SEAT: &str = "SELECT call_id, user_id, client, session_id, generation, joined_at, muted,
    deafened, camera, sharing, may_speak, may_use_camera, may_share, missing_since,
    reported_at, renew_at FROM call_seats";

fn seat(raw: RawSeat) -> Result<Seat> {
    let (
        call,
        user,
        client,
        session,
        generation,
        joined_at,
        muted,
        deafened,
        camera,
        sharing,
        may_speak,
        may_use_camera,
        may_share,
        missing_since,
        reported_at,
        renew_at,
    ) = raw;
    Ok(Seat {
        call: stored_id(call)?,
        user: stored_id(user)?,
        client: stored_id(client)?,
        session,
        generation,
        joined_at,
        media: Media {
            muted,
            deafened,
            camera,
            sharing,
        },
        rights: Rights {
            speak: may_speak,
            camera: may_use_camera,
            share: may_share,
        },
        missing_since,
        reported_at,
        renew_at,
    })
}

pub(super) async fn seat_of(db: &mut PgConnection, user: &Id) -> Result<Option<Seat>> {
    sqlx::query_as::<_, RawSeat>(&format!("{SEAT} WHERE user_id = $1"))
        .bind(user.as_str())
        .fetch_optional(db)
        .await?
        .map(seat)
        .transpose()
}

/// Everyone in these calls, in the order in which they came.
pub(super) async fn seats(db: &mut PgConnection, calls: &[&Id]) -> Result<Vec<Seat>> {
    let ids: Vec<&str> = calls.iter().map(|id| id.as_str()).collect();
    let sql = format!("{SEAT} WHERE call_id = ANY($1) ORDER BY joined_at, generation");
    let rows = sqlx::query_as::<_, RawSeat>(&sql)
        .bind(ids)
        .fetch_all(db)
        .await?;
    rows.into_iter().map(seat).collect()
}

/// Writes a seat as it is now. The generation tells a new one from a changed one.
pub(super) async fn put_seat(db: &mut PgConnection, seat: &Seat) -> Result<()> {
    sqlx::query(
        "INSERT INTO call_seats (call_id, user_id, client, session_id, generation, joined_at,
            muted, deafened, camera, sharing, may_speak, may_use_camera, may_share, missing_since,
            reported_at, renew_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
         ON CONFLICT (user_id) DO UPDATE SET call_id = $1, client = $3, session_id = $4,
            generation = $5, joined_at = $6, muted = $7, deafened = $8, camera = $9,
            sharing = $10, may_speak = $11, may_use_camera = $12, may_share = $13,
            missing_since = $14, reported_at = $15, renew_at = $16",
    )
    .bind(seat.call.as_str())
    .bind(seat.user.as_str())
    .bind(seat.client.as_str())
    .bind(&seat.session)
    .bind(seat.generation)
    .bind(seat.joined_at)
    .bind(seat.media.muted)
    .bind(seat.media.deafened)
    .bind(seat.media.camera)
    .bind(seat.media.sharing)
    .bind(seat.rights.speak)
    .bind(seat.rights.camera)
    .bind(seat.rights.share)
    .bind(seat.missing_since)
    .bind(seat.reported_at)
    .bind(seat.renew_at)
    .execute(db)
    .await?;
    Ok(())
}

/// Whom these calls are ringing now.
pub(super) async fn ringing(db: &mut PgConnection, calls: &[&Id]) -> Result<Vec<(Id, Id)>> {
    let ids: Vec<&str> = calls.iter().map(|id| id.as_str()).collect();
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT call_id, user_id FROM call_rings
         WHERE call_id = ANY($1) AND state = 'ringing' ORDER BY call_id, user_id",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(call, user)| Ok((stored_id(call)?, stored_id(user)?)))
        .collect()
}

/// Changes the rings that are in one of the `from` states, for one person or for
/// everyone. Returns whose changed.
pub(super) async fn set_rings(
    db: &mut PgConnection,
    call: &Id,
    user: Option<&Id>,
    from: &[&str],
    to: &str,
) -> Result<Vec<Id>> {
    let users: Vec<String> = sqlx::query_scalar(
        "UPDATE call_rings SET state = $4 WHERE call_id = $1
         AND ($2::text IS NULL OR user_id = $2) AND state = ANY($3) RETURNING user_id",
    )
    .bind(call.as_str())
    .bind(user.map(Id::as_str))
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await?;
    users.into_iter().map(stored_id).collect()
}

/// Ends one person's ring. Returns whether there was one. Then [`settle`] and
/// [`save`] the call.
pub(super) async fn stop_ringing(ctx: &mut Ctx, call: &Row, user: &Id, to: &str) -> Result<bool> {
    let stopped = set_rings(ctx.db(), &call.id, Some(user), &["ringing"], to).await?;
    if stopped.is_empty() {
        return Ok(false);
    }
    watch::tell(ctx, call, CallMoment::RingStopped(stopped)).await?;
    Ok(true)
}

/// Whether a moderator silenced or removed someone in this call.
pub(super) async fn limits(db: &mut PgConnection, call: &Id, user: &Id) -> Result<(bool, bool)> {
    let row = sqlx::query_as::<_, (bool, bool)>(
        "SELECT silenced, removed FROM call_limits WHERE call_id = $1 AND user_id = $2",
    )
    .bind(call.as_str())
    .bind(user.as_str())
    .fetch_optional(db)
    .await?;
    Ok(row.unwrap_or_default())
}

/// Whether this server can carry such a call and the workspace wants it to.
pub(super) fn available(state: &State, settings: &Settings, kind: CallKind) -> bool {
    livekit::configured(state.env())
        && settings.voice_enabled
        && (kind == CallKind::Voice || settings.video_enabled)
}

/// What someone may send in a call. An error if they may not be in it at all.
///
/// This is the whole rule. It is asked for every entry and every grant, and for
/// each seat again when anything about access changes.
pub(super) async fn rights(
    state: &State,
    db: &mut PgConnection,
    call: &Row,
    user: &Id,
    now: i64,
) -> Result<Rights> {
    let member = access::allowed(db, user, Permission::Connect, &call.scope(), now).await?;
    let settings = access::settings(db).await?;
    if !available(state, &settings, call.kind) {
        return Err(Error::denied());
    }
    let (silenced, removed) = limits(db, &call.id, user).await?;
    if removed {
        return Err(Error::new(
            Code::Denied,
            "A moderator removed you from this call.",
        ));
    }
    watch::admitted(state, db, call, user, now).await?;
    Ok(Rights {
        speak: member.has(Permission::Speak) && !silenced,
        camera: member.has(Permission::UseVideo) && settings.video_enabled,
        share: member.has(Permission::Stream) && settings.screen_share_enabled,
    })
}

/// Why a seat ends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Leaving {
    /// They left, moved, or lost their connection.
    Free,
    /// They may no longer hear this call.
    Barred,
}

/// Has LiveKit put a seat out and refuse its tokens, soon after the commit and
/// until it has confirmed it.
pub(super) async fn evict(
    ctx: &mut Ctx,
    room: &str,
    identity: &str,
    leaving: Leaving,
) -> Result<()> {
    let now = ctx.now;
    note_eviction(ctx, room, identity, leaving).await?;
    Room::look(ctx, room, now).await
}

/// The same for a job that puts them out itself.
pub(super) async fn note_eviction(
    ctx: &mut Ctx,
    room: &str,
    identity: &str,
    leaving: Leaving,
) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO call_evictions AS e (room, identity, at, barred) VALUES ($1, $2, $3, $4)
         ON CONFLICT (room, identity) DO UPDATE SET at = $3, done_at = NULL,
            barred = e.barred OR $4",
    )
    .bind(room)
    .bind(identity)
    .bind(now)
    .bind(leaving == Leaving::Barred)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Ends one seat. Then [`settle`] and [`save`] the call.
pub(super) async fn vacate(
    ctx: &mut Ctx,
    call: &mut Row,
    seat: &Seat,
    leaving: Leaving,
) -> Result<()> {
    sqlx::query("DELETE FROM call_seats WHERE user_id = $1 AND generation = $2")
        .bind(seat.user.as_str())
        .bind(seat.generation)
        .execute(ctx.db())
        .await?;
    let room = call.room.clone();
    evict(ctx, &room, &identity(&seat.user, seat.generation), leaving).await?;
    if call.sharer.as_ref() == Some(&seat.user) {
        call.sharer = None;
    }
    watch::tell(ctx, call, CallMoment::Left(seat.user.clone())).await
}

/// Gives a seat other rights, and turns off what it no longer may send. Returns
/// whether that changed anything.
pub(super) async fn limit(
    ctx: &mut Ctx,
    call: &mut Row,
    seat: &Seat,
    rights: Rights,
) -> Result<bool> {
    let media = Media {
        muted: seat.media.muted || !rights.speak,
        camera: seat.media.camera && rights.camera,
        sharing: seat.media.sharing && rights.share,
        ..seat.media
    };
    if (media, rights) == (seat.media, seat.rights) {
        return Ok(false);
    }
    if !media.sharing && call.sharer.as_ref() == Some(&seat.user) {
        call.sharer = None;
    }
    let (room, now) = (call.room.clone(), ctx.now);
    let old = seat.rights;
    let narrower = (old.speak && !rights.speak)
        || (old.camera && !rights.camera)
        || (old.share && !rights.share);
    let next = Seat {
        media,
        rights,
        renew_at: match narrower {
            true => Some(now + RENEW_MS),
            false => seat.renew_at,
        },
        ..seat.clone()
    };
    put_seat(ctx.db(), &next).await?;
    Room::look(ctx, &room, now).await?;
    Ok(true)
}

/// Ends the call for everyone. Then [`save`] it.
pub(super) async fn end(ctx: &mut Ctx, call: &mut Row, because: EndedBecause) -> Result<()> {
    let now = ctx.now;
    for seat in seats(ctx.db(), &[&call.id]).await? {
        vacate(ctx, call, &seat, Leaving::Free).await?;
    }
    let stopped: Vec<Id> = ringing(ctx.db(), &[&call.id])
        .await?
        .into_iter()
        .map(|(_, user)| user)
        .collect();
    let missed = set_rings(ctx.db(), &call.id, None, &["ringing", "quiet"], "missed").await?;
    call.status = CallStatus::Ended;
    call.ended = Some((now, because));
    call.sharer = None;
    if because != EndedBecause::Alone {
        // Otherwise the notice can say how long the wait was.
        call.alone = None;
    }
    let room = call.room.clone();
    Room::look(ctx, &room, now).await?;
    if !stopped.is_empty() {
        watch::tell(ctx, call, CallMoment::RingStopped(stopped)).await?;
    }
    watch::tell(ctx, call, CallMoment::Ended { because, missed }).await
}

async fn alone_ms(state: &State, db: &mut PgConnection) -> Result<i64> {
    let env = administration::environment(state, db).await?;
    // A mistyped value must not keep a lone caller connected forever.
    let seconds = env
        .get("AULORA_CALL_ALONE_TIMEOUT_SECONDS")
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|seconds| (60..=86_400).contains(seconds))
        .unwrap_or(ALONE_SECONDS);
    Ok(seconds * 1000)
}

/// Starts the countdown of someone who is alone.
pub(super) async fn count_down(ctx: &mut Ctx, call: &mut Row) -> Result<()> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    call.alone = Some((now, now + alone_ms(&state, ctx.db()).await?));
    Ok(())
}

/// What follows from who is in the call and who is being rung. Call it after any
/// change of either, then [`save`].
pub(super) async fn settle(ctx: &mut Ctx, call: &mut Row) -> Result<()> {
    if call.over() {
        return Ok(());
    }
    let (state, now) = (ctx.state.clone(), ctx.now);
    let people = seats(ctx.db(), &[&call.id]).await?.len();
    if call.status == CallStatus::Ringing {
        let unanswered = people == 0
            || call.due().is_some_and(|due| due <= now)
            || ringing(ctx.db(), &[&call.id]).await?.is_empty();
        if unanswered {
            return end(ctx, call, EndedBecause::Unanswered).await;
        }
        return Ok(());
    }
    if people == 0 {
        return end(ctx, call, EndedBecause::Finished).await;
    }
    if people > 1 || watch::held_open(&state, ctx.db(), call, now).await? {
        call.alone = None;
        return Ok(());
    }
    match call.alone {
        None => count_down(ctx, call).await?,
        Some((_, deadline)) if deadline <= now => {
            return end(ctx, call, EndedBecause::Alone).await;
        }
        Some(_) => {}
    }
    Ok(())
}

/// Writes the call, announces it, and comes back to it when it is due.
pub(super) async fn save(ctx: &mut Ctx, call: &mut Row) -> Result<()> {
    call.version += 1;
    sqlx::query(
        "UPDATE calls SET status = $2, version = $3, room = $4, room_generation = $5,
            last_seat = $6, sharer = $7, alone_since = $8, alone_deadline = $9, ended_at = $10,
            ended_because = $11, asked_at = $12 WHERE id = $1",
    )
    .bind(call.id.as_str())
    .bind(status_name(call.status))
    .bind(call.version)
    .bind(&call.room)
    .bind(call.room_generation)
    .bind(call.last_seat)
    .bind(call.sharer.as_ref().map(Id::as_str))
    .bind(call.alone.map(|(since, _)| since))
    .bind(call.alone.map(|(_, deadline)| deadline))
    .bind(call.ended.map(|(at, _)| at))
    .bind(call.ended.map(|(_, because)| reason_name(because)))
    .bind(call.asked)
    .execute(ctx.db())
    .await?;
    ctx.emit(CALLS, "call", json!({"id": call.id}));
    remind(ctx, call).await
}

pub(super) async fn remind(ctx: &mut Ctx, call: &Row) -> Result<()> {
    let Some(due) = call.due() else {
        return Ok(());
    };
    let job = Deadline {
        call: call.id.clone(),
    };
    ctx.enqueue(&job, Some(call.id.as_str()), due).await
}
