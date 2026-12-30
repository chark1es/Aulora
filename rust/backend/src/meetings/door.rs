//! Getting into a meeting: joining it, waiting for it, and knocking.
use super::{
    MeetingMoment, STREAM, gate, guests, plan,
    store::{self, Row, Standing, Viewer},
    turn, watch,
};
use crate::{
    Ctx, Error, Handle, Result,
    access::{self, Permission, Scope},
    calls::{self, Seated},
    limit, stored_id,
};
use aulora_api::{
    Id,
    access::Addon,
    calls::Entry,
    meetings::{
        AdmitEarly, AdmitWaiting, AskToJoin, Asked, Claim, DeclineWaiting, JoinMeeting,
        MeetingEntry, MeetingStatus, StopAsking, Waiting, WaitingKind, WaitingState,
    },
};
use serde_json::json;
use sqlx::PgConnection;

const MINUTE_MS: i64 = 60_000;
/// How long a knock waits for an answer.
const KNOCK_MS: i64 = 10 * MINUTE_MS;
/// The longest that someone waits for a meeting to open before they ask again.
const EARLY_MS: i64 = 12 * 60 * MINUTE_MS;
/// After being turned away.
const COOLDOWN_MS: i64 = MINUTE_MS;
/// Whoever waits or was let in is kept for this long after the meeting.
const GRACE_MS: i64 = 10 * MINUTE_MS;
const MAX_WAITING: i64 = 25;
const MAX_ADMITTED: i64 = 100;
const TRIES: usize = 5;

/// An admission lasts for the whole meeting, so that people can come back.
pub(super) fn admitted_until(meeting: &Row, now: i64) -> i64 {
    meeting.ends_at().max(now) + GRACE_MS
}

/// How long someone waits for it to open.
fn early_until(meeting: &Row, now: i64) -> i64 {
    (meeting.opens_at() + GRACE_MS).min(now + EARLY_MS)
}

/// The meeting has other times now. Whoever was let in stays so until its new end, and whoever
/// came early waits for the new beginning. Nobody who was turned away or whose time is over
/// comes back by this.
pub(super) async fn move_times(ctx: &mut Ctx, meeting: &Row) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "UPDATE meeting_waiting SET expires_at = CASE state
            WHEN 'admitted' THEN $3::bigint ELSE $4::bigint END
         WHERE meeting_id = $1 AND expires_at > $2
         AND (state = 'admitted' OR (state = 'waiting' AND kind = 'early'))",
    )
    .bind(meeting.id.as_str())
    .bind(now)
    .bind(admitted_until(meeting, now))
    .bind(early_until(meeting, now))
    .execute(ctx.db())
    .await?;
    told(ctx, &meeting.id);
    Ok(())
}

fn told(ctx: &mut Ctx, meeting: &Id) {
    ctx.emit(STREAM, "waiting", json!({"meeting": meeting}));
}

/// Someone at the door, and how they stand to the meeting.
struct Caller {
    meeting: Row,
    viewer: Viewer,
    standing: Standing,
}

/// Locks a meeting for a member who may be in calls there. One that they can't see
/// doesn't exist, unless a host has let them in.
async fn arrive(ctx: &mut Ctx, id: &Id) -> Result<Caller> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    access::require_addon(ctx.db(), Addon::ScheduledCalls).await?;
    let found = store::find(ctx.db(), id).await?;
    let found = found.ok_or_else(Error::not_found)?;
    let connect = Permission::Connect;
    // As in 1.x, in the workspace and in the channel.
    let workspace = Scope::Workspace;
    access::require(ctx.db(), &user, connect, &workspace, now).await?;
    if let Some(channel) = &found.channel {
        let scope = Scope::Channel(channel.clone());
        access::require(ctx.db(), &user, connect, &scope, now).await?;
    }
    let meeting = store::lock(ctx.db(), id).await?;
    let meeting = meeting.ok_or_else(Error::not_found)?;
    let viewer = store::viewer(ctx.db(), &user, now).await?;
    let standing = store::standing(ctx.db(), &viewer, &meeting, now).await?;
    if !standing.allowed {
        store::sees(&state, ctx.db(), &viewer, &meeting, now).await?;
    }
    Ok(Caller {
        meeting,
        viewer,
        standing,
    })
}

async fn set_call(db: &mut PgConnection, meeting: &Id, call: Option<&Id>) -> Result<()> {
    sqlx::query("UPDATE meetings SET call_id = $2 WHERE id = $1")
        .bind(meeting.as_str())
        .bind(call.map(Id::as_str))
        .execute(db)
        .await?;
    Ok(())
}

/// The live call that a meeting may use: its own, or one of its channel that no
/// other meeting has.
pub(super) enum Room {
    Own(Id),
    /// It can be claimed.
    Free(Id),
    /// Another meeting has it.
    Occupied,
    None,
}

pub(super) async fn room(db: &mut PgConnection, meeting: &Row) -> Result<Room> {
    if let Some(call) = plan::live_call(db, meeting).await? {
        return Ok(Room::Own(call));
    }
    let Some(channel) = &meeting.channel else {
        return Ok(Room::None);
    };
    let Some(call) = calls::call_in(db, channel).await? else {
        return Ok(Room::None);
    };
    Ok(match store::of_call(db, &call).await? {
        Some(_) => Room::Occupied,
        None => Room::Free(call),
    })
}

/// Who of these would have to leave if the meeting took their call over. A guest
/// stays only with a link to the meeting itself.
pub(super) async fn uninvited(
    db: &mut PgConnection,
    meeting: &Row,
    here: &[Seated],
    now: i64,
) -> Result<Vec<Seated>> {
    let mut out = Vec::new();
    for seat in here {
        let stays = if seat.guest {
            !meeting.invite_only || guests::came_for(db, &seat.who, &meeting.id).await?
        } else {
            match store::viewer(db, &seat.who, now).await {
                Ok(viewer) => {
                    let standing = store::standing(db, &viewer, meeting, now).await?;
                    gate::welcomes(meeting, standing, now)
                }
                Err(Error::Failure(_)) => false,
                Err(e) => return Err(e),
            }
        };
        if !stays {
            out.push(seat.clone());
        }
    }
    Ok(out)
}

/// Makes a call of the channel the meeting's own. It puts nobody out: ask
/// [`uninvited`] first, with the call held.
pub(super) async fn claim(ctx: &mut Ctx, meeting: &mut Row, call: &Id) -> Result<()> {
    set_call(ctx.db(), &meeting.id, Some(call)).await?;
    meeting.call = Some(call.clone());
    plan::changed(ctx, &meeting.id);
    // Its guests are now the business of those who may join the meeting.
    guests::tell_again(ctx, None, Some(call)).await
}

impl Handle for JoinMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<MeetingEntry> {
        let Caller {
            mut meeting,
            standing,
            ..
        } = arrive(ctx, &self.meeting).await?;
        let (user, now) = (ctx.user()?, ctx.now);
        if !meeting.is_live() || now >= meeting.ends_at() {
            return Ok(MeetingEntry::Ended);
        }
        let open = meeting.is_open(now);
        if !open && !standing.early() {
            let opens_at = meeting.opens_at();
            return Ok(MeetingEntry::NotOpen { opens_at });
        }
        if !standing.allowed {
            return Ok(MeetingEntry::MustAsk);
        }
        let with = calls::Entering {
            client: &self.client,
            takeover: self.takeover,
            decodes: &self.decodes,
        };
        let before = meeting.call.clone();
        let mut entered = None;
        for _ in 0..TRIES {
            // Written first, because entering asks this meeting who may.
            let (call, displaced) = match room(ctx.db(), &meeting).await? {
                Room::Own(call) => (call, Vec::new()),
                Room::Free(call) => {
                    let here = calls::hold_call(ctx, &call, &user).await?;
                    let out = uninvited(ctx.db(), &meeting, &here, now).await?;
                    let agreed = self.claim.as_ref().is_some_and(|claim| {
                        claim.call == call && out.iter().all(|seat| seat.generation <= claim.seen)
                    });
                    if !out.is_empty() && !agreed {
                        set_call(ctx.db(), &meeting.id, before.as_ref()).await?;
                        return Ok(in_use(call, &here, &out));
                    }
                    claim(ctx, &mut meeting, &call).await?;
                    (call, out)
                }
                Room::Occupied => return Ok(MeetingEntry::Occupied),
                Room::None => {
                    let call = ctx.new_id();
                    claim(ctx, &mut meeting, &call).await?;
                    let channel = meeting.channel.as_ref();
                    let entry = calls::open_call(ctx, &call, channel, &with).await?;
                    match entry {
                        Some(entry) => entered = Some((entry, Vec::new())),
                        None => {
                            // The channel has got a call in the meantime.
                            meeting.call = None;
                            continue;
                        }
                    }
                    break;
                }
            };
            let entry = calls::enter_call(ctx, &call, &with, &displaced).await?;
            if let Some(entry) = entry {
                entered = Some((entry, displaced));
                break;
            }
            meeting.call = None;
        }
        let Some((entry, displaced)) = entered else {
            return Err(Error::conflict("This call keeps changing. Try again."));
        };
        let Entry::Joined { call, created, .. } = &entry else {
            // They didn't get in, so nothing else may have changed either.
            set_call(ctx.db(), &meeting.id, before.as_ref()).await?;
            return Ok(MeetingEntry::Entered { entry });
        };
        if !displaced.is_empty() {
            let visitors: Vec<&Id> = displaced
                .iter()
                .filter(|seat| seat.guest)
                .map(|seat| &seat.who)
                .collect();
            guests::displaced(ctx, &visitors).await?;
            let about = json!({"call": call.id, "displaced": displaced.len()});
            access::audit(ctx, "scheduledCall.claim", Some(&meeting.id), about).await?;
        }
        if open && meeting.status == MeetingStatus::Scheduled {
            turn::open(ctx, &mut meeting).await?;
            turn::plan(ctx, &meeting).await?;
        }
        // An admission stays, so that they can come back.
        sqlx::query(
            "DELETE FROM meeting_waiting WHERE meeting_id = $1 AND user_id = $2
             AND state <> 'admitted'",
        )
        .bind(meeting.id.as_str())
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        plan::changed(ctx, &meeting.id);
        told(ctx, &meeting.id);
        if *created {
            let about = json!({"call": call.id, "early": !open});
            access::audit(ctx, "scheduledCall.open", Some(&meeting.id), about).await?;
        }
        Ok(MeetingEntry::Entered { entry })
    }
}

/// Asks before anyone is put out. Whoever gets this answer sees the channel, and so
/// everyone in its call.
fn in_use(call: Id, here: &[Seated], out: &[Seated]) -> MeetingEntry {
    let members = out.iter().filter(|seat| !seat.guest);
    MeetingEntry::InUse {
        claim: Claim {
            call,
            seen: here.iter().map(|seat| seat.generation).max().unwrap_or(0),
        },
        count: out.len() as i64,
        people: members.map(|seat| seat.who.clone()).collect(),
    }
}

type RawWaiting = (String, String, String, String, i64, i64);

fn waiting((meeting, user, kind, state, requested_at, expires_at): RawWaiting) -> Result<Waiting> {
    Ok(Waiting {
        meeting: stored_id(meeting)?,
        user: stored_id(user)?,
        kind: match kind.as_str() {
            "early" => WaitingKind::Early,
            _ => WaitingKind::Knock,
        },
        state: match state.as_str() {
            "waiting" => WaitingState::Waiting,
            "admitted" => WaitingState::Admitted,
            _ => WaitingState::Declined,
        },
        requested_at,
        expires_at,
    })
}

/// Who waits, was let in or was turned away at these meetings.
pub(super) async fn at_the_door(
    db: &mut PgConnection,
    meetings: &[&Id],
    now: i64,
) -> Result<Vec<Waiting>> {
    let ids: Vec<&str> = meetings.iter().map(|id| id.as_str()).collect();
    let rows = sqlx::query_as::<_, RawWaiting>(
        "SELECT meeting_id, user_id, kind, state, requested_at, expires_at FROM meeting_waiting
         WHERE meeting_id = ANY($1) AND expires_at > $2 ORDER BY requested_at, user_id",
    )
    .bind(ids)
    .bind(now)
    .fetch_all(db)
    .await?;
    rows.into_iter().map(waiting).collect()
}

/// Whom to tell about a knock: whoever planned it, and those on its list who may
/// answer too. Other managers see it when they look.
async fn hosts(db: &mut PgConnection, meeting: &Row, now: i64) -> Result<Vec<Id>> {
    let mut hosts = Vec::new();
    let candidates: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM members WHERE user_id = $1
            OR user_id IN (SELECT user_id FROM meeting_people WHERE meeting_id = $2)
         ORDER BY user_id",
    )
    .bind(meeting.created_by.as_str())
    .bind(meeting.id.as_str())
    .fetch_all(&mut *db)
    .await?;
    for user in candidates {
        let user = stored_id(user)?;
        match store::viewer(db, &user, now).await {
            Ok(viewer) if viewer.hosts(meeting) => hosts.push(user),
            Ok(_) | Err(Error::Failure(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hosts)
}

impl Handle for AskToJoin {
    async fn run(self, ctx: &mut Ctx) -> Result<Asked> {
        let Caller {
            meeting,
            viewer,
            standing,
        } = arrive(ctx, &self.meeting).await?;
        let now = ctx.now;
        if !meeting.is_live() || now >= meeting.ends_at() {
            return Err(Error::conflict("This meeting is over."));
        }
        if standing.allowed && (meeting.is_open(now) || standing.early()) {
            return Ok(Asked::Join);
        }
        let user = viewer.user.clone();
        let there = at_the_door(ctx.db(), &[&meeting.id], now).await?;
        let own = there.iter().find(|waiting| waiting.user == user);
        if let Some(own) = own.filter(|own| own.state == WaitingState::Declined) {
            let retry_at = own.expires_at;
            return Ok(Asked::Declined { retry_at });
        }
        limit::take(ctx.db(), now, &format!("meetings.ask:{user}"), 20, 20).await?;
        let waits = |waiting: &&Waiting| waiting.state == WaitingState::Waiting;
        let count = there.iter().filter(waits).count() as i64;
        let again = own.filter(waits);
        if again.is_none() && count >= MAX_WAITING {
            return Err(Error::conflict(
                "Too many people are waiting. Try again in a moment.",
            ));
        }
        let (kind, expires_at) = match standing.allowed {
            true => ("early", early_until(&meeting, now)),
            false => ("knock", now + KNOCK_MS),
        };
        let row = sqlx::query_as::<_, RawWaiting>(
            "INSERT INTO meeting_waiting AS w (meeting_id, user_id, kind, state, requested_at,
                expires_at) VALUES ($1, $2, $3, 'waiting', $4, $5)
             ON CONFLICT (meeting_id, user_id) DO UPDATE SET kind = $3, state = 'waiting',
                requested_at = $6, expires_at = $5, decided_by = NULL
             RETURNING meeting_id, user_id, kind, state, requested_at, expires_at",
        )
        .bind(meeting.id.as_str())
        .bind(user.as_str())
        .bind(kind)
        .bind(now)
        .bind(expires_at)
        .bind(again.map_or(now, |waiting| waiting.requested_at))
        .fetch_one(ctx.db())
        .await?;
        if again.is_none() {
            told(ctx, &meeting.id);
            if !standing.allowed {
                let hosts = hosts(ctx.db(), &meeting, now).await?;
                watch::tell(ctx, &meeting, MeetingMoment::Knocked { by: user, hosts }).await?;
            }
        }
        let waiting = waiting(row)?;
        Ok(Asked::Waiting { waiting })
    }
}

impl Handle for StopAsking {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        let gone = sqlx::query(
            "DELETE FROM meeting_waiting WHERE meeting_id = $1 AND user_id = $2
             AND state <> 'declined'",
        )
        .bind(self.meeting.as_str())
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        if gone.rows_affected() > 0 {
            told(ctx, &self.meeting);
        }
        Ok(())
    }
}

async fn live_host(ctx: &mut Ctx, id: &Id) -> Result<Row> {
    let meeting = plan::host(ctx, id).await?;
    match meeting.is_live() {
        true => Ok(meeting),
        false => Err(Error::conflict("This meeting is over.")),
    }
}

/// Answers everyone who waits and is one of these. Returns how many that were.
async fn answer(
    ctx: &mut Ctx,
    meeting: &Row,
    user: Option<&Id>,
    state: &str,
    expires_at: i64,
) -> Result<i64> {
    let (host, now) = (ctx.user()?, ctx.now);
    let done = sqlx::query(
        "UPDATE meeting_waiting SET state = $4, expires_at = $5, decided_by = $6
         WHERE meeting_id = $1 AND state = 'waiting' AND expires_at > $3
         AND CASE WHEN $2::text IS NULL THEN kind = 'early' ELSE user_id = $2 END",
    )
    .bind(meeting.id.as_str())
    .bind(user.map(Id::as_str))
    .bind(now)
    .bind(state)
    .bind(expires_at)
    .bind(host.as_str())
    .execute(ctx.db())
    .await?;
    let admitted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM meeting_waiting
         WHERE meeting_id = $1 AND state = 'admitted' AND expires_at > $2",
    )
    .bind(meeting.id.as_str())
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    if state == "admitted" && admitted > MAX_ADMITTED {
        return Err(Error::conflict("This meeting can't let in more people."));
    }
    told(ctx, &meeting.id);
    Ok(done.rows_affected() as i64)
}

fn no_longer() -> Error {
    Error::conflict("They aren't waiting any more.")
}

impl Handle for AdmitWaiting {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let meeting = live_host(ctx, &self.meeting).await?;
        let until = admitted_until(&meeting, ctx.now);
        if answer(ctx, &meeting, Some(&self.user), "admitted", until).await? == 0 {
            return Err(no_longer());
        }
        plan::changed(ctx, &meeting.id);
        let about = json!({"member": self.user});
        access::audit(ctx, "scheduledCall.waitingAdmit", Some(&meeting.id), about).await
    }
}

impl Handle for DeclineWaiting {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let meeting = live_host(ctx, &self.meeting).await?;
        let until = ctx.now + COOLDOWN_MS;
        if answer(ctx, &meeting, Some(&self.user), "declined", until).await? == 0 {
            return Err(no_longer());
        }
        let about = json!({"member": self.user});
        access::audit(
            ctx,
            "scheduledCall.waitingDecline",
            Some(&meeting.id),
            about,
        )
        .await
    }
}

impl Handle for AdmitEarly {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let meeting = live_host(ctx, &self.meeting).await?;
        let until = admitted_until(&meeting, ctx.now);
        let count = answer(ctx, &meeting, None, "admitted", until).await?;
        if count > 0 {
            plan::changed(ctx, &meeting.id);
            let about = json!({"count": count});
            let action = "scheduledCall.waitingAdmitAll";
            access::audit(ctx, action, Some(&meeting.id), about).await?;
        }
        Ok(count)
    }
}
