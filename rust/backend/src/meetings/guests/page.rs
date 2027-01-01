//! The only requests that work without an account. Each proves itself with the
//! guest's token and reaches one call, and no answer names an account.
use super::{
    Guest, GuestStatus, guest, hash, host,
    links::{Link, by_code, unusable},
    open, seal,
};
use crate::{
    Address, Ctx, Error, Result, State, access, calls,
    http::Body,
    hub::Wake,
    limit,
    meetings::{door, one_line, store as meetings, transcripts},
    usage::Turn,
};
use aulora_api::{
    Id,
    access::Addon,
    calls::{Call, CallStatus, Granted, Relay, SeatState},
    guests::{
        GuestMedia, GuestOptOut, GuestPerson, GuestRoom, GuestTicket, GuestView, Knock, LOBBY_MS,
        LinkCode, MAX_AFFILIATION, MAX_NAME, Preview, TOKEN_PREFIX, Watch, path, well_formed,
    },
    transcripts::AudioTicket,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State as Shared},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Transaction};
use std::{collections::HashMap, time::Duration};
use tokio::{
    sync::broadcast::error::RecvError,
    time::{Instant, timeout_at},
};

/// How long a watch waits for news. Proxies often give up after a minute.
const PATIENCE: Duration = Duration::from_secs(25);
/// Requests of one link that can wait at the same time.
const MAX_PENDING: i64 = 10;
const MAX_BODY: usize = 8 * 1024;

pub(in crate::meetings) fn routes() -> Router<State> {
    Router::new()
        .route(path::PREVIEW, post(preview))
        .route(path::KNOCK, post(knock))
        .route(path::WATCH, post(watch))
        .route(path::GRANT, post(grant))
        .route(path::RELAY, post(relay))
        .route(path::MEDIA, post(media))
        .route(path::REPORT, post(report))
        .route(path::TICKET, post(ticket))
        .route(path::OPT_OUT, post(opt_out))
        .route(path::LEAVE, post(leave))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

/// An answer that no cache on the way may keep.
struct Private<T>(T);
impl<T: Serialize> IntoResponse for Private<T> {
    fn into_response(self) -> Response {
        let mut response = Json(self.0).into_response();
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }
}

fn token(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
        .filter(|token| well_formed(token, TOKEN_PREFIX))
        .ok_or_else(unusable)
}

/// A place at the database for a request with this token.
async fn turn(state: &State, from: &Address, headers: &HeaderMap) -> Result<Turn> {
    let token = hash(token(headers)?);
    state.guests().turn(from, Some(&token)).await
}

/// One moment of the database, and the time just before it.
async fn moment(state: &State) -> Result<(Transaction<'static, Postgres>, i64)> {
    let now = state.now();
    let mut tx = state.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok((tx, now))
}

async fn is_on(db: &mut PgConnection) -> Result<()> {
    match access::settings(db)
        .await?
        .addons
        .contains(&Addon::GuestCalls)
    {
        true => Ok(()),
        false => Err(unusable()),
    }
}

async fn by_token(db: &mut PgConnection, token: &str) -> Result<Option<Guest>> {
    let found = sqlx::query(AssertSqlSafe(format!(
        "{} WHERE g.token_hash = $1",
        super::GUEST
    )))
    .bind(hash(token))
    .fetch_optional(db)
    .await?;
    found.map(guest).transpose()
}

/// A guest who is in a call now. Everyone else gets the same answer.
async fn admitted(db: &mut PgConnection, headers: &HeaderMap, now: i64) -> Result<Guest> {
    is_on(db).await?;
    let found = by_token(db, token(headers)?).await?;
    found.filter(|guest| guest.is_in(now)).ok_or_else(unusable)
}

/// Where a link leads now.
struct Target {
    title: Option<String>,
    starts_at: Option<i64>,
    opens_at: Option<i64>,
    /// The call that one can knock at.
    call: Option<Id>,
}

async fn target(state: &State, db: &mut PgConnection, link: &Link, now: i64) -> Result<Target> {
    if let Some(channel) = &link.channel {
        let mut call = calls::call_in(db, channel).await?;
        if let Some(id) = &call {
            let meeting = meetings::of_call(db, id).await?;
            // Its guests come with a link to the meeting, and nobody could let this one in.
            if meeting.is_some_and(|meeting| meeting.is_live() && meeting.invite_only) {
                call = None;
            }
        }
        return Ok(Target {
            title: None,
            starts_at: None,
            opens_at: None,
            call,
        });
    }
    let id = link.meeting.as_ref().ok_or_else(unusable)?;
    let meeting = meetings::find(db, id).await?;
    let meeting = meeting
        .filter(|meeting| meeting.is_live() && now < meeting.ends_at())
        .ok_or_else(unusable)?;
    let call = match door::room(db, &meeting).await? {
        door::Room::Own(call) | door::Room::Free(call) => Some(call),
        door::Room::Occupied | door::Room::None => None,
    };
    Ok(Target {
        title: Some(meetings::open(state, &meeting.id, &meeting.title)),
        starts_at: Some(meeting.starts_at),
        opens_at: Some(meeting.opens_at()),
        call: call.filter(|_| meeting.is_open(now)),
    })
}

/// Guessing a code is hopeless, but it costs a query each time.
async fn slow_down(state: &State, from: &Address, what: &str, per_minute: u32) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let what = format!("guests.{what}");
    limit::take_from(&mut db, state.now(), &what, from, per_minute, per_minute).await
}

async fn preview(
    Shared(state): Shared<State>,
    from: Address,
    Body(wire): Body<LinkCode>,
) -> Result<Private<Preview>> {
    let _turn = state.guests().turn(&from, None).await?;
    slow_down(&state, &from, "preview", 60).await?;
    let (mut tx, now) = moment(&state).await?;
    is_on(&mut tx).await?;
    let link = by_code(&mut tx, &wire.code, now, false).await?;
    let target = target(&state, &mut tx, &link, now).await?;
    Ok(Private(Preview {
        open: target.call.is_some(),
        title: target.title,
        starts_at: target.starts_at,
        opens_at: target.opens_at,
    }))
}

async fn knock(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
    Body(wire): Body<Knock>,
) -> Result<Private<()>> {
    let _turn = state.guests().turn(&from, None).await?;
    slow_down(&state, &from, "knock", 60).await?;
    let secret = token(&headers)?;
    let name = one_line(&wire.name);
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(Error::invalid(format!(
            "Enter a name of up to {MAX_NAME} characters."
        )));
    }
    let affiliation = one_line(wire.affiliation.as_deref().unwrap_or_default());
    if affiliation.chars().count() > MAX_AFFILIATION {
        return Err(Error::invalid(format!(
            "The company can have at most {MAX_AFFILIATION} characters."
        )));
    }
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    is_on(ctx.db()).await?;
    let link = by_code(ctx.db(), &wire.code, now, true).await;
    if by_token(ctx.db(), secret).await?.is_some() {
        // The answer to the first try was lost. The link may have run out since.
        return Ok(Private(()));
    }
    let link = link?;
    limit::take(ctx.db(), now, &format!("guests.link:{}", link.id), 10, 10).await?;
    let (blocked, pending): (bool, i64) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM guest_blocks WHERE link_id = $1 AND client_hash = $2),
            (SELECT count(*) FROM guests WHERE link_id = $1 AND status = 'pending'
                AND expires_at > $3)",
    )
    .bind(link.id.as_str())
    .bind(hash(wire.client.as_str()))
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    if blocked {
        return Err(unusable());
    }
    let call = target(&state, ctx.db(), &link, now).await?.call;
    let call = call.ok_or_else(|| Error::conflict("The call hasn't started yet."))?;
    if pending >= MAX_PENDING {
        return Err(Error::conflict(
            "Too many people are waiting to join. Try again in a moment.",
        ));
    }
    let id = ctx.new_id();
    let company = match affiliation.is_empty() {
        true => None,
        false => Some(seal(&state, &id, &affiliation)?),
    };
    sqlx::query(
        "INSERT INTO guests (id, link_id, token_hash, name, affiliation, client, status, call_id,
            requested_at, expires_at, decodes)
         VALUES ($1, $2, $3, $4, $5, $6, 'pending', $7, $8, $9, $10)",
    )
    .bind(id.as_str())
    .bind(link.id.as_str())
    .bind(hash(secret))
    .bind(seal(&state, &id, &name)?)
    .bind(company)
    .bind(wire.client.as_str())
    .bind(call.as_str())
    .bind(now)
    .bind(now + LOBBY_MS)
    .bind(calls::codec_names(&wire.decodes))
    .execute(ctx.db())
    .await?;
    host::lobby_changed(&mut ctx, &call);
    ctx.commit().await?;
    Ok(Private(()))
}

/// The names of members, as their accounts have them.
async fn names(db: &mut PgConnection, call: &Call) -> Result<HashMap<String, String>> {
    let users: Vec<&str> = call.participants.iter().map(|p| p.user.as_str()).collect();
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT user_id, name FROM accounts WHERE user_id = ANY($1)")
            .bind(users)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().collect())
}

/// What the guest sees of the call, and the meeting that it is for.
async fn room(
    state: &State,
    db: &mut PgConnection,
    guest: &Guest,
    now: i64,
) -> Result<Option<(GuestRoom, Option<Id>)>> {
    let Some(call) = calls::guest_call(state, db, &guest.id, now).await? else {
        return Ok(None);
    };
    let names = names(db, &call).await?;
    let link = sqlx::query_scalar::<_, Option<String>>(
        "SELECT m.title FROM guest_links l JOIN meetings m ON m.id = l.meeting_id
         WHERE l.id = $1",
    );
    let title = link
        .bind(guest.link.as_str())
        .fetch_optional(&mut *db)
        .await?;
    let meeting = meetings::of_call(db, &call.id).await?;
    let id = meeting.as_ref().map(|meeting| meeting.id.clone());
    let title = match (title.flatten(), meeting) {
        (Some(title), Some(meeting)) => Some(meetings::open(state, &meeting.id, &title)),
        _ => None,
    };
    let opted_out = match &call.transcript {
        Some(transcript) => transcripts::guest_is_out(db, transcript, &guest.id).await?,
        None => false,
    };
    let rights = call
        .participants
        .iter()
        .find_map(|person| person.rights)
        .unwrap_or_default();
    let people = call.participants.into_iter().map(|person| GuestPerson {
        own: person.user == guest.id,
        name: match &person.guest {
            Some(name) => name.clone(),
            None => names
                .get(person.user.as_str())
                .cloned()
                .unwrap_or_else(|| "Participant".into()),
        },
        guest: person.guest.is_some(),
        identity: person.identity,
        joined_at: person.joined_at,
        media: person.media,
        silenced: person.silenced,
    });
    let room = GuestRoom {
        title,
        status: call.status,
        room: call.room,
        started_at: call.started_at,
        people: people.collect(),
        rights,
        transcript: call.transcript,
        opted_out,
        report: call.report,
    };
    Ok(Some((room, id)))
}

/// What a guest sees now, and the call and the meeting that this is about.
async fn look(state: &State, from: &Address, token: &str) -> Result<(GuestView, Vec<Id>)> {
    let _turn = state.guests().turn(from, Some(&hash(token))).await?;
    let (mut tx, now) = moment(state).await?;
    let db = &mut *tx;
    is_on(db).await?;
    let guest = by_token(db, token).await?.ok_or_else(unusable)?;
    let mut status = guest.status;
    let mut inside = None;
    let mut about = Vec::from_iter(guest.call.clone());
    if matches!(status, GuestStatus::Pending | GuestStatus::Admitted) {
        // Said here, without waiting for the sweep.
        let live = match &guest.call {
            Some(call) => calls::live_call(db, call).await?.is_some(),
            None => false,
        };
        if guest.expires_at <= now {
            status = GuestStatus::Expired;
        } else if !live {
            status = GuestStatus::Left;
        } else if status == GuestStatus::Admitted {
            if let Some((room, meeting)) = room(state, db, &guest, now).await? {
                inside = Some(room);
                about.extend(meeting);
            }
            if inside
                .as_ref()
                .is_none_or(|room| room.status == CallStatus::Ended)
            {
                (status, inside) = (GuestStatus::Left, None);
            }
        }
    }
    let affiliation = guest.affiliation.as_deref();
    let mut view = GuestView {
        version: String::new(),
        status,
        name: open(state, &guest.id, &guest.name),
        affiliation: affiliation.map(|text| open(state, &guest.id, text)),
        expires_at: guest.expires_at,
        room: inside,
    };
    let digest = Sha256::digest(serde_json::to_vec(&view)?);
    view.version = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    Ok((view, about))
}

/// Whether something may have changed for a guest of this call and this meeting. Other calls
/// change all the time, and each look costs some questions to the database.
fn concerns(wake: &Wake, about: &[Id]) -> bool {
    match wake {
        Wake::Guests(id) => about.contains(id),
        // Guests may have been turned off.
        Wake::Resync | Wake::Access(None) => true,
        Wake::Stream(_) | Wake::Access(Some(_)) | Wake::Released(_) | Wake::Signal { .. } => false,
    }
}

async fn watch(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
    Body(wire): Body<Watch>,
) -> Result<Private<GuestView>> {
    let token = token(&headers)?;
    let watching = state.guests().watch(&hash(token));
    tokio::select! {
        biased;
        // Whoever has that many pages open comes back later. After a reload nobody hears this.
        () = watching.is_over() => Err(Error::rate_limited(PATIENCE.as_millis() as u64)),
        view = news(&state, &from, token, wire.known.as_deref()) => Ok(Private(view?)),
    }
}

/// What a guest sees, once it is something else than `known`, or after a while.
async fn news(
    state: &State,
    from: &Address,
    token: &str,
    known: Option<&str>,
) -> Result<GuestView> {
    // Before the first look, so that nothing falls in between.
    let mut wakes = state.hub().subscribe();
    let until = Instant::now() + PATIENCE;
    loop {
        let (view, about) = look(state, from, token).await?;
        if known != Some(view.version.as_str()) {
            return Ok(view);
        }
        loop {
            match timeout_at(until, wakes.recv()).await {
                Ok(Ok(wake)) if concerns(&wake, &about) => break,
                Ok(Ok(_)) => {}
                Ok(Err(RecvError::Lagged(_))) => break,
                Err(_) | Ok(Err(RecvError::Closed)) => {
                    // Read again: a request or a visit may just have run out.
                    return Ok(look(state, from, token).await?.0);
                }
            }
        }
    }
}

async fn grant(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
) -> Result<Private<Granted>> {
    let _turn = turn(&state, &from, &headers).await?;
    let (mut tx, now) = moment(&state).await?;
    let guest = admitted(&mut tx, &headers, now).await?;
    Ok(Private(
        calls::guest_grant(&state, &mut tx, &guest.id, now).await?,
    ))
}

async fn relay(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
) -> Result<Private<Option<Relay>>> {
    let _turn = turn(&state, &from, &headers).await?;
    let (mut tx, now) = moment(&state).await?;
    let guest = admitted(&mut tx, &headers, now).await?;
    let relay = calls::guest_relay(&state, &mut tx, &guest.id, now).await?;
    Ok(Private(relay))
}

async fn media(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
    Body(wire): Body<GuestMedia>,
) -> Result<Private<SeatState>> {
    let _turn = turn(&state, &from, &headers).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let guest = admitted(ctx.db(), &headers, now).await?;
    let key = format!("guests.media:{}", guest.id);
    limit::take(ctx.db(), now, &key, 60, 120).await?;
    let GuestMedia {
        muted,
        deafened,
        camera,
    } = wire;
    let state = calls::guest_media(&mut ctx, &guest.id, muted, deafened, camera).await?;
    ctx.commit().await?;
    Ok(Private(state))
}

async fn report(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
) -> Result<Private<SeatState>> {
    let _turn = turn(&state, &from, &headers).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let guest = admitted(ctx.db(), &headers, now).await?;
    let state = calls::guest_connected(&mut ctx, &guest.id).await?;
    ctx.commit().await?;
    Ok(Private(state))
}

async fn ticket(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
    Body(wire): Body<GuestTicket>,
) -> Result<Private<AudioTicket>> {
    let _turn = turn(&state, &from, &headers).await?;
    let (mut tx, now) = moment(&state).await?;
    let guest = admitted(&mut tx, &headers, now).await?;
    let call = guest.call.ok_or_else(unusable)?;
    let asked = &wire.transcript;
    let ticket = transcripts::guest_ticket(&state, &mut tx, &call, asked, &guest.id, now).await?;
    Ok(Private(ticket))
}

async fn opt_out(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
    Body(wire): Body<GuestOptOut>,
) -> Result<Private<()>> {
    let _turn = turn(&state, &from, &headers).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let guest = admitted(ctx.db(), &headers, now).await?;
    let call = guest.call.ok_or_else(unusable)?;
    transcripts::guest_opts_out(&mut ctx, &call, &wire.transcript, &guest.id, wire.out).await?;
    // Their own view shows it.
    host::lobby_changed(&mut ctx, &call);
    ctx.commit().await?;
    Ok(Private(()))
}

/// Leaves the lobby or the call. A second try finds nothing to do.
async fn leave(
    Shared(state): Shared<State>,
    from: Address,
    headers: HeaderMap,
) -> Result<Private<()>> {
    let _turn = turn(&state, &from, &headers).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let Some(guest) = by_token(ctx.db(), token(&headers)?).await? else {
        return Ok(Private(()));
    };
    calls::unseat_guest(&mut ctx, &guest.id, false).await?;
    let done = sqlx::query(
        "UPDATE guests SET status = 'left', expires_at = $2
         WHERE id = $1 AND status IN ('pending', 'admitted')",
    )
    .bind(guest.id.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    if done.rows_affected() > 0
        && let Some(call) = &guest.call
    {
        host::lobby_changed(&mut ctx, call);
    }
    ctx.commit().await?;
    Ok(Private(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_looks_again_only_after_a_change_of_their_own_call() {
        let id = |name: &str| Id::new(name).unwrap();
        let about = [id("call"), id("meeting")];
        for (wake, wanted) in [
            (Wake::Guests(id("call")), true),
            (Wake::Guests(id("meeting")), true),
            (Wake::Guests(id("another")), false),
            (Wake::Stream("calls".into()), false),
            (Wake::Stream("meetings".into()), false),
            (Wake::Access(Some(id("mira"))), false),
            (Wake::Access(None), true),
            (Wake::Resync, true),
        ] {
            assert_eq!(concerns(&wake, &about), wanted, "{wake:?}");
        }
    }
}
