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
    Ctx, Env, Error, Result, State,
    access::{self, Member, Permission, Scope},
    administration, bots, stored_id,
};
use aulora_api::{
    Code, Id,
    access::Settings,
    calls::{CallKind, CallStatus, EndedBecause, Media, RING_MS, Rights, VideoCodec},
};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};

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
    /// Being written now.
    pub transcript: Option<Id>,
    /// It rang nobody, because its initiator had called too often.
    pub unrung: bool,
}

const ROW: &str = "SELECT id, channel_id, kind, status, initiator, started_at, version, room,
    room_generation, last_seat, sharer, alone_since, alone_deadline, ended_at, ended_because,
    asked_at, transcript, unrung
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

fn row(raw: PgRow) -> Result<Row> {
    let because = match raw.try_get::<Option<&str>, _>("ended_because")? {
        None => None,
        Some("finished") => Some(EndedBecause::Finished),
        Some("alone") => Some(EndedBecause::Alone),
        Some("unanswered") => Some(EndedBecause::Unanswered),
        Some("lost") => Some(EndedBecause::Lost),
        Some(_) => return Err(unknown("reason")),
    };
    let since: Option<i64> = raw.try_get("alone_since")?;
    let ended_at: Option<i64> = raw.try_get("ended_at")?;
    Ok(Row {
        id: id(&raw, "id")?,
        channel: maybe_id(&raw, "channel_id")?,
        kind: match raw.try_get::<&str, _>("kind")? {
            "voice" => CallKind::Voice,
            "video" => CallKind::Video,
            _ => return Err(unknown("kind of call")),
        },
        status: match raw.try_get::<&str, _>("status")? {
            "ringing" => CallStatus::Ringing,
            "active" => CallStatus::Active,
            "ended" => CallStatus::Ended,
            _ => return Err(unknown("state of a call")),
        },
        initiator: id(&raw, "initiator")?,
        started_at: raw.try_get("started_at")?,
        version: raw.try_get("version")?,
        room: raw.try_get("room")?,
        room_generation: raw.try_get("room_generation")?,
        last_seat: raw.try_get("last_seat")?,
        sharer: maybe_id(&raw, "sharer")?,
        alone: since.zip(raw.try_get("alone_deadline")?),
        ended: ended_at.zip(because),
        asked: raw.try_get("asked_at")?,
        transcript: maybe_id(&raw, "transcript")?,
        unrung: raw.try_get("unrung")?,
    })
}

fn id(raw: &PgRow, column: &str) -> Result<Id> {
    stored_id(raw.try_get(column)?)
}

fn maybe_id(raw: &PgRow, column: &str) -> Result<Option<Id>> {
    let value: Option<String> = raw.try_get(column)?;
    value.map(stored_id).transpose()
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
    sqlx::query(AssertSqlSafe(format!("{ROW} WHERE id = $1")))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?
        .map(row)
        .transpose()
}

/// The live call of a channel.
pub(super) async fn live_in(db: &mut PgConnection, channel: &Id) -> Result<Option<Id>> {
    let id: Option<String> =
        sqlx::query_scalar("SELECT id FROM calls WHERE channel_id = $1 AND status <> 'ended'")
            .bind(channel.as_str())
            .fetch_optional(db)
            .await?;
    id.map(stored_id).transpose()
}

/// Who sits in the live call of a channel. A guest's ID is that of no account.
pub(crate) async fn seated_in(db: &mut PgConnection, channel: &Id) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT s.user_id FROM call_seats s JOIN calls c ON c.id = s.call_id
         WHERE c.channel_id = $1 AND c.status <> 'ended'",
    )
    .bind(channel.as_str())
    .fetch_all(db)
    .await?)
}

/// Finds a call for a member who may be in it as far as their permissions go. One
/// that they can't see doesn't exist. Take it before any other lock.
pub(super) async fn reach(ctx: &mut Ctx, id: &Id) -> Result<(Row, Member)> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    access::hold(ctx.db()).await?;
    reach_as(&state, ctx.db(), &user, now, id).await
}

/// The same for a question, which can't lock anything. A command holds the policy first.
pub(super) async fn reach_as(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    now: i64,
    id: &Id,
) -> Result<(Row, Member)> {
    let call = find(&mut *db, id).await?.ok_or_else(Error::not_found)?;
    let scope = call.scope();
    let member = access::allowed(&mut *db, user, Permission::Connect, &scope, now).await?;
    if call.channel.is_none() && !call.over() {
        watch::admitted(state, &mut *db, &call, user, now).await?;
    }
    Ok((call, member))
}

pub(super) async fn live(db: &mut PgConnection) -> Result<Vec<Row>> {
    let sql = format!("{ROW} WHERE status <> 'ended' ORDER BY started_at, id");
    let rows = sqlx::query(AssertSqlSafe(sql)).fetch_all(db).await?;
    rows.into_iter().map(row).collect()
}

pub(super) async fn named(db: &mut PgConnection, ids: &[Id]) -> Result<Vec<Row>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let rows = sqlx::query(AssertSqlSafe(format!("{ROW} WHERE id = ANY($1)")))
        .bind(ids)
        .fetch_all(db)
        .await?;
    rows.into_iter().map(row).collect()
}

pub(super) async fn lock(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    sqlx::query(AssertSqlSafe(format!("{ROW} WHERE id = $1 FOR UPDATE")))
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
    pub key: Id,
    /// Sealed. Whoever has one is a guest.
    pub guest_name: Option<String>,
    /// What the client said that it can show.
    pub decodes: Vec<VideoCodec>,
    /// The newest share that it began, also once that is over.
    pub share: Option<Id>,
}

impl Seat {
    /// Who this seat is in LiveKit. Not the account: guests see it too.
    pub fn identity(&self) -> String {
        format!("{}#{}", self.key, self.generation)
    }
    pub fn is_guest(&self) -> bool {
        self.guest_name.is_some()
    }
}

const SEAT: &str = "SELECT call_id, user_id, client, session_id, generation, joined_at, muted,
    deafened, camera, sharing, may_speak, may_use_camera, may_share, missing_since,
    reported_at, renew_at, key, guest_name, decodes, share FROM call_seats";

fn seat(raw: PgRow) -> Result<Seat> {
    Ok(Seat {
        call: id(&raw, "call_id")?,
        user: id(&raw, "user_id")?,
        client: id(&raw, "client")?,
        session: raw.try_get("session_id")?,
        generation: raw.try_get("generation")?,
        joined_at: raw.try_get("joined_at")?,
        media: Media {
            muted: raw.try_get("muted")?,
            deafened: raw.try_get("deafened")?,
            camera: raw.try_get("camera")?,
            sharing: raw.try_get("sharing")?,
        },
        rights: Rights {
            speak: raw.try_get("may_speak")?,
            camera: raw.try_get("may_use_camera")?,
            share: raw.try_get("may_share")?,
        },
        missing_since: raw.try_get("missing_since")?,
        reported_at: raw.try_get("reported_at")?,
        renew_at: raw.try_get("renew_at")?,
        key: id(&raw, "key")?,
        guest_name: raw.try_get("guest_name")?,
        decodes: codecs(&raw.try_get::<Vec<String>, _>("decodes")?),
        share: maybe_id(&raw, "share")?,
    })
}

/// As they are stored: only those that a call can use, and each once.
pub(crate) fn codec_names(codecs: &[VideoCodec]) -> Vec<&'static str> {
    VideoCodec::USED
        .into_iter()
        .filter(|codec| codecs.contains(codec))
        .filter_map(codec_name)
        .collect()
}

fn codec_name(codec: VideoCodec) -> Option<&'static str> {
    match codec {
        VideoCodec::Vp8 => Some("vp8"),
        VideoCodec::Vp9 => Some("vp9"),
        VideoCodec::Av1 => Some("av1"),
        VideoCodec::Other => None,
    }
}

pub(crate) fn codecs(names: &[String]) -> Vec<VideoCodec> {
    let is_stored = |codec: &VideoCodec| {
        codec_name(*codec).is_some_and(|name| names.iter().any(|stored| stored == name))
    };
    VideoCodec::USED.into_iter().filter(is_stored).collect()
}

/// What LiveKit lets through, as `LIVEKIT_VIDEO_CODECS` says to both. Whoever has a
/// LiveKit of their own says it there too. VP8 is always allowed, and every other
/// codec that a call can use if the setting is empty.
pub(super) fn allowed(env: &Env) -> Vec<VideoCodec> {
    let setting = env.get("LIVEKIT_VIDEO_CODECS").unwrap_or_default();
    if setting.trim().is_empty() {
        return VideoCodec::USED.to_vec();
    }
    let mut names = vec!["vp8".to_owned()];
    for part in setting.split(',') {
        // `mime: video/vp9`, as LiveKit's own list has it, or only `vp9`.
        let name = part.trim().to_ascii_lowercase();
        let name = name.strip_prefix("mime:").unwrap_or(&name).trim();
        names.push(name.strip_prefix("video/").unwrap_or(name).to_owned());
    }
    codecs(&names)
}

/// What all of these can show, of what is allowed. VP8 is what everybody can, also
/// whoever didn't say.
pub(super) fn common<'a>(
    allowed: &[VideoCodec],
    seats: impl IntoIterator<Item = &'a Seat>,
) -> Vec<VideoCodec> {
    let mut seats = seats.into_iter().peekable();
    if seats.peek().is_none() {
        return vec![VideoCodec::Vp8];
    }
    let mut common = allowed.to_vec();
    for seat in seats {
        common.retain(|codec| *codec == VideoCodec::Vp8 || seat.decodes.contains(codec));
    }
    common
}

pub(super) async fn seat_of(db: &mut PgConnection, user: &Id) -> Result<Option<Seat>> {
    sqlx::query(AssertSqlSafe(format!("{SEAT} WHERE user_id = $1")))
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
    let rows = sqlx::query(AssertSqlSafe(sql))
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
            reported_at, renew_at, key, guest_name, decodes, share)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
            $19, $20)
         ON CONFLICT (user_id) DO UPDATE SET call_id = $1, client = $3, session_id = $4,
            generation = $5, joined_at = $6, muted = $7, deafened = $8, camera = $9,
            sharing = $10, may_speak = $11, may_use_camera = $12, may_share = $13,
            missing_since = $14, reported_at = $15, renew_at = $16,
            key = $17, guest_name = $18, decodes = $19, share = $20",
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
    .bind(seat.key.as_str())
    .bind(&seat.guest_name)
    .bind(codec_names(&seat.decodes))
    .bind(seat.share.as_ref().map(Id::as_str))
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

/// Whether a moderator has put this account out of a call. With somebody who holds a bot goes the
/// bot, or they would hear everything through it.
pub(super) async fn is_out(db: &mut PgConnection, call: &Id, user: &Id) -> Result<bool> {
    let mut all = bots::holders_of(&mut *db, user).await?;
    all.push(user.clone());
    let all: Vec<&str> = all.iter().map(Id::as_str).collect();
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM call_limits
            WHERE call_id = $1 AND user_id = ANY($2) AND removed)",
    )
    .bind(call.as_str())
    .bind(all)
    .fetch_one(db)
    .await?)
}

pub(super) fn put_out() -> Error {
    Error::new(Code::Denied, "A moderator removed you from this call.")
}

/// Whether this server can carry such a call and the workspace wants it to.
pub(super) fn available(state: &State, settings: &Settings, kind: CallKind) -> bool {
    livekit::configured(state.env())
        && state.call_address().is_right()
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
    who: Who<'_>,
    now: i64,
) -> Result<Rights> {
    let user = who.id();
    let member = match who {
        Who::Member(user) => {
            let scope = call.scope();
            Some(access::allowed(db, user, Permission::Connect, &scope, now).await?)
        }
        // A guest has no account and no permissions, only a host's word.
        Who::Guest(_) => None,
    };
    let settings = access::settings(db).await?;
    if !available(state, &settings, call.kind) {
        return Err(Error::denied());
    }
    let (silenced, removed) = limits(db, &call.id, user).await?;
    let is_bot = member.as_ref().is_some_and(Member::is_bot);
    if removed || (is_bot && is_out(db, &call.id, user).await?) {
        return Err(put_out());
    }
    let Some(member) = member else {
        watch::guest_admitted(state, db, call, user, now).await?;
        return Ok(Rights {
            speak: !silenced,
            camera: settings.video_enabled,
            // As in 1.x.
            share: false,
        });
    };
    watch::admitted(state, db, call, user, now).await?;
    Ok(Rights {
        speak: member.has(Permission::Speak) && !silenced,
        camera: member.has(Permission::UseVideo) && settings.video_enabled,
        share: member.has(Permission::Stream) && settings.screen_share_enabled,
    })
}

/// Someone who is in a call, or wants to be.
#[derive(Clone, Copy, Debug)]
pub(super) enum Who<'a> {
    Member(&'a Id),
    /// Their session. A member's ID never means a guest.
    Guest(&'a Id),
}

impl<'a> Who<'a> {
    pub fn id(self) -> &'a Id {
        match self {
            Self::Member(id) | Self::Guest(id) => id,
        }
    }
    pub fn of(seat: &'a Seat) -> Self {
        if seat.is_guest() {
            Self::Guest(&seat.user)
        } else {
            Self::Member(&seat.user)
        }
    }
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

/// The same for a job that puts them out itself. Until LiveKit has done it, the first time
/// counts: asking again must not make it look new.
pub(super) async fn note_eviction(
    ctx: &mut Ctx,
    room: &str,
    identity: &str,
    leaving: Leaving,
) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO call_evictions AS e (room, identity, at, barred) VALUES ($1, $2, $3, $4)
         ON CONFLICT (room, identity) DO UPDATE SET
            at = CASE WHEN e.done_at IS NULL THEN e.at ELSE $3 END, done_at = NULL,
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
    evict(ctx, &room, &seat.identity(), leaving).await?;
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
    call.transcript = None;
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

/// Whether the call is over. One whose time ran out ends here, even if no job has come to it
/// yet: until then nobody may enter it or make it last longer.
pub(super) async fn is_over(ctx: &mut Ctx, call: &mut Row) -> Result<bool> {
    if call.due().is_some_and(|due| due <= ctx.now) {
        settle(ctx, call).await?;
        if call.over() {
            save(ctx, call).await?;
        }
    }
    Ok(call.over())
}

/// Writes the call, announces it, and comes back to it when it is due.
pub(super) async fn save(ctx: &mut Ctx, call: &mut Row) -> Result<()> {
    call.version += 1;
    sqlx::query(
        "UPDATE calls SET status = $2, version = $3, room = $4, room_generation = $5,
            last_seat = $6, sharer = $7, alone_since = $8, alone_deadline = $9, ended_at = $10,
            ended_because = $11, asked_at = $12, transcript = $13, unrung = $14 WHERE id = $1",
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
    .bind(call.transcript.as_ref().map(Id::as_str))
    .bind(call.unrung)
    .execute(ctx.db())
    .await?;
    ctx.emit(CALLS, "call", json!({"id": call.id}));
    ctx.guests_look(&call.id);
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

#[cfg(test)]
mod tests {
    use super::*;
    use VideoCodec::{Av1, Vp8, Vp9};

    #[test]
    fn the_setting_is_read_as_livekit_reads_it() {
        let read = |text: &str| allowed(&Env::new([("LIVEKIT_VIDEO_CODECS", text)]));
        assert_eq!(allowed(&Env::new([("LIVEKIT_URL", "")])), [Vp8, Vp9, Av1]);
        assert_eq!(read(" "), [Vp8, Vp9, Av1]);
        assert_eq!(read("mime: video/vp8, mime: video/av1"), [Vp8, Av1]);
        assert_eq!(read("mime: video/vp8"), [Vp8]);
        assert_eq!(read("VP8,vp9"), [Vp8, Vp9]);
        // Not every client can show it, whatever LiveKit would let through.
        assert_eq!(read("mime: video/vp8, mime: video/h264"), [Vp8]);
        assert_eq!(read("vp9"), [Vp8, Vp9], "a camera needs VP8");
    }
}
