//! People without an account: their links, the lobby, and what they may do.
//!
//! **Locks.** A link, then a call, then a guest.
mod host;
mod links;
mod page;

pub(super) use host::{lobby, lobby_changed};
pub(super) use page::routes;

use super::STREAM;
use crate::{Ctx, Module, Result, State, access, calls, stored_id};
use aulora_api::{
    Id,
    access::Addon,
    guests::{self as api, GuestStatus},
};
use aulora_crypto::{Context, scope};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};

pub(super) fn add(module: Module) -> Module {
    module
        .command::<api::CreateGuestLink>()
        .command::<api::RevokeGuestLink>()
        .command::<api::AdmitGuest>()
        .command::<api::DenyGuest>()
        .command::<api::RemoveGuest>()
        .query::<api::GuestLinks>()
        .query::<api::GetLobby>()
}

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

#[derive(Clone, Debug)]
struct Guest {
    id: Id,
    link: Id,
    /// Who made that link.
    link_by: Id,
    name: String,
    affiliation: Option<String>,
    client: Option<String>,
    decodes: Vec<String>,
    status: GuestStatus,
    call: Option<Id>,
    requested_at: i64,
    admitted_at: Option<i64>,
    expires_at: i64,
}

const GUEST: &str =
    "SELECT g.id, g.link_id, g.name, g.affiliation, g.client, g.decodes, g.status, g.call_id,
    g.requested_at, g.admitted_at, g.expires_at,
    (SELECT l.created_by FROM guest_links l WHERE l.id = g.link_id) AS link_by FROM guests g";

fn guest(raw: PgRow) -> Result<Guest> {
    let call: Option<String> = raw.try_get("call_id")?;
    Ok(Guest {
        id: stored_id(raw.try_get("id")?)?,
        link: stored_id(raw.try_get("link_id")?)?,
        link_by: stored_id(raw.try_get("link_by")?)?,
        name: raw.try_get("name")?,
        affiliation: raw.try_get("affiliation")?,
        client: raw.try_get("client")?,
        decodes: raw.try_get("decodes")?,
        status: match raw.try_get::<&str, _>("status")? {
            "pending" => GuestStatus::Pending,
            "admitted" => GuestStatus::Admitted,
            "denied" => GuestStatus::Denied,
            "removed" => GuestStatus::Removed,
            "left" => GuestStatus::Left,
            "displaced" => GuestStatus::Displaced,
            "put_out" => GuestStatus::PutOut,
            _ => GuestStatus::Expired,
        },
        call: call.map(stored_id).transpose()?,
        requested_at: raw.try_get("requested_at")?,
        admitted_at: raw.try_get("admitted_at")?,
        expires_at: raw.try_get("expires_at")?,
    })
}

impl Guest {
    fn waits(&self, now: i64) -> bool {
        self.status == GuestStatus::Pending && self.expires_at > now
    }
    fn is_in(&self, now: i64) -> bool {
        self.status == GuestStatus::Admitted && self.expires_at > now
    }
}

async fn find(db: &mut PgConnection, id: &Id) -> Result<Option<Guest>> {
    let found = sqlx::query(AssertSqlSafe(format!("{GUEST} WHERE g.id = $1")))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?;
    found.map(guest).transpose()
}

async fn lock(db: &mut PgConnection, id: &Id) -> Result<Option<Guest>> {
    let found = sqlx::query(AssertSqlSafe(format!("{GUEST} WHERE g.id = $1 FOR UPDATE")))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?;
    found.map(guest).transpose()
}

fn context(guest: &Id) -> Context {
    Context::new(scope::GUEST_IDENTITY).record(guest.as_str())
}

fn seal(state: &State, guest: &Id, text: &str) -> Result<String> {
    let sealed = state.keys().seal_string(&context(guest), text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

fn open(state: &State, guest: &Id, sealed: &str) -> String {
    let opened = state.keys().open_string(&context(guest), sealed);
    opened.unwrap_or_else(|_| "Guest".into())
}

/// The name of a guest, for a transcript. `None` if this isn't one.
pub(super) async fn name(state: &State, db: &mut PgConnection, id: &Id) -> Result<Option<String>> {
    let found = find(db, id).await?;
    Ok(found.map(|guest| open(state, &guest.id, &guest.name)))
}

/// Whether a host has let this guest into this call. Nobody is, while guests are
/// turned off for the workspace: that puts out those who are here.
pub(super) async fn is_admitted(
    db: &mut PgConnection,
    call: &Id,
    id: &Id,
    now: i64,
) -> Result<bool> {
    let settings = access::settings(db).await?;
    if !settings.addons.contains(&Addon::GuestCalls) {
        return Ok(false);
    }
    let found = find(db, id).await?;
    Ok(found.is_some_and(|guest| guest.is_in(now) && guest.call.as_ref() == Some(call)))
}

/// A seat ended. If it was a guest's, so is their visit.
pub(super) async fn left(ctx: &mut Ctx, who: &Id) -> Result<()> {
    let now = ctx.now;
    let call: Option<Option<String>> = sqlx::query_scalar(
        "UPDATE guests SET status = 'left', expires_at = $2
         WHERE id = $1 AND status = 'admitted' RETURNING call_id",
    )
    .bind(who.as_str())
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    if let Some(Some(call)) = call {
        lobby_changed(ctx, &stored_id(call)?);
    }
    Ok(())
}

/// Whether a guest came with a link to this meeting.
pub(super) async fn came_for(db: &mut PgConnection, guest: &Id, meeting: &Id) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM guests g JOIN guest_links l ON l.id = g.link_id
            WHERE g.id = $1 AND l.meeting_id = $2)",
    )
    .bind(guest.as_str())
    .bind(meeting.as_str())
    .fetch_one(db)
    .await?)
}

/// Says why the visits that have just ended did.
pub(super) async fn displaced(ctx: &mut Ctx, guests: &[&Id]) -> Result<()> {
    let ids: Vec<&str> = guests.iter().map(|id| id.as_str()).collect();
    sqlx::query("UPDATE guests SET status = 'displaced' WHERE id = ANY($1) AND status = 'left'")
        .bind(ids)
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// Whoever answers for guests may be somebody else now: this person, or with `None` anybody.
/// They get the lobby again, or hear that it isn't theirs, so that no name stays on a screen. For
/// one call, or for each that has guests.
pub(super) async fn tell_again(ctx: &mut Ctx, user: Option<&Id>, call: Option<&Id>) -> Result<()> {
    let now = ctx.now;
    let calls: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT call_id FROM guests
         WHERE status IN ('pending', 'admitted') AND expires_at > $1 AND call_id IS NOT NULL
            AND ($2::text IS NULL OR call_id = $2) ORDER BY call_id",
    )
    .bind(now)
    .bind(call.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for call in calls {
        ctx.emit(STREAM, "lobby", json!({"call": call, "user": user}));
    }
    Ok(())
}

/// Somebody may have lost their place in a call: this person, or with `None` anybody. The guests
/// whom they let in go with them, because nobody who may be there has vouched for those, and one
/// of them can be that person. Whom somebody else let in stays. For one call, or for each.
///
/// It doesn't matter whether they have a seat, and leaving a call loses nothing. It reads and
/// saves calls, so nothing may save an older row of one afterwards.
pub(super) async fn put_out_with(
    ctx: &mut Ctx,
    user: Option<&Id>,
    call: Option<&Id>,
) -> Result<()> {
    let now = ctx.now;
    let inside: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT call_id, admitted_by, id FROM guests
         WHERE status = 'admitted' AND expires_at > $1 AND call_id IS NOT NULL
            AND admitted_by IS NOT NULL AND ($2::text IS NULL OR admitted_by = $2)
            AND ($3::text IS NULL OR call_id = $3) ORDER BY call_id, admitted_by, id",
    )
    .bind(now)
    .bind(user.map(Id::as_str))
    .bind(call.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for (call, by, id) in inside {
        let (call, by, id) = (stored_id(call)?, stored_id(by)?, stored_id(id)?);
        // The call may have ended with the guest before.
        let Some(running) = calls::live_call(ctx.db(), &call).await? else {
            continue;
        };
        if !host::may_be_in(ctx.db(), &by, &running, now).await? {
            put_out(ctx, &call, &by, &id, "hostLostPlace").await?;
        }
    }
    Ok(())
}

async fn put_out(ctx: &mut Ctx, call: &Id, by: &Id, guest: &Id, because: &str) -> Result<()> {
    calls::unseat_guest(ctx, guest, true).await?;
    // Without a seat, nothing else would say so.
    left(ctx, guest).await?;
    // Why it is over, for the guest. They aren't told about whom.
    sqlx::query("UPDATE guests SET status = 'put_out' WHERE id = $1 AND status = 'left'")
        .bind(guest.as_str())
        .execute(ctx.db())
        .await?;
    let about = json!({"call": call, "because": because, "admittedBy": by});
    access::audit(ctx, "guestCall.remove", Some(guest), about).await
}

/// A bot has stopped, because somebody who held it lost their place somewhere. Its links end, and
/// the guests whom it let in go, wherever the bot itself may still be.
pub(crate) async fn end_guests_of(ctx: &mut Ctx, bot: &Id) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "UPDATE guest_links SET revoked_at = $2 WHERE created_by = $1 AND revoked_at IS NULL",
    )
    .bind(bot.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    let inside: Vec<(String, String)> = sqlx::query_as(
        "SELECT call_id, id FROM guests WHERE status = 'admitted' AND admitted_by = $1
            AND call_id IS NOT NULL ORDER BY call_id, id",
    )
    .bind(bot.as_str())
    .fetch_all(ctx.db())
    .await?;
    for (call, guest) in inside {
        let (call, guest) = (stored_id(call)?, stored_id(guest)?);
        put_out(ctx, &call, bot, &guest, "botStopped").await?;
    }
    Ok(())
}

/// Nobody can wait for a call that is over.
pub(super) async fn call_ended(ctx: &mut Ctx, call: &Id) -> Result<()> {
    let now = ctx.now;
    let done = sqlx::query(
        "UPDATE guests SET status = 'left', expires_at = $2
         WHERE call_id = $1 AND status IN ('pending', 'admitted')",
    )
    .bind(call.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    if done.rows_affected() > 0 {
        lobby_changed(ctx, call);
    }
    Ok(())
}

/// Requests that nobody answered and visits that took too long. Old rows go too.
/// Links stay, because the log speaks of them.
pub(super) async fn sweep(state: &State) -> Result<()> {
    /// How long a finished visit can still be asked for, as in 1.x.
    const KEEP_MS: i64 = 60 * 60 * 1000;
    let now = state.now();
    sqlx::query(
        "UPDATE guests SET status = 'expired' WHERE status = 'pending' AND expires_at <= $1",
    )
    .bind(now)
    .execute(state.pool())
    .await?;
    let over: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM guests WHERE status = 'admitted' AND expires_at <= $1 LIMIT 100",
    )
    .bind(now)
    .fetch_all(state.pool())
    .await?;
    for id in over {
        let mut ctx = Ctx::begin(state, None).await?;
        let id = stored_id(id)?;
        calls::unseat_guest(&mut ctx, &id, true).await?;
        // Without a seat, nothing else would say so.
        left(&mut ctx, &id).await?;
        ctx.commit().await?;
    }
    sqlx::query(
        "DELETE FROM guests WHERE ctid = ANY(ARRAY(SELECT ctid FROM guests
            WHERE status NOT IN ('pending', 'admitted') AND expires_at <= $1 LIMIT 1000))",
    )
    .bind(now - KEEP_MS)
    .execute(state.pool())
    .await?;
    Ok(())
}
