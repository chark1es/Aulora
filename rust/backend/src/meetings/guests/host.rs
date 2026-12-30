//! What members do about guests: seeing the lobby, letting in, and putting out.
use super::{Guest, GuestStatus, find, guest, hash, links, lock, open};
use crate::{
    Answer, CallInfo, Ctx, Error, Handle, Result, State, View,
    access::{self, Permission, Scope},
    calls::{self, Seating},
    meetings::{
        STREAM, door,
        store::{self as meetings, Row},
        transcripts, turn,
    },
};
use aulora_api::{
    Id,
    access::Addon,
    guests::{
        AdmitGuest, DenyGuest, GetLobby, Lobby, LobbyGuest, MAX_GUESTS, RemoveGuest, STAY_MS,
    },
    meetings::MeetingStatus,
};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection};

const MAX_BLOCKED: i64 = 50;

pub(in crate::meetings) fn lobby_changed(ctx: &mut Ctx, call: &Id) {
    ctx.emit(STREAM, "lobby", json!({"call": call}));
    ctx.guests_look(call);
}

/// Whether this member answers for the guests of a call: with `ManageGuestAccess`,
/// or by being in the call and having made one of its links that isn't revoked.
///
/// Either way they have to be able to join the call themselves. Otherwise they could let
/// themselves in as a guest, and would see the names of guests where they aren't welcome. Whoever
/// is in a timeout answers for nobody.
pub(super) async fn in_charge(
    db: &mut PgConnection,
    user: &Id,
    call: &Id,
    now: i64,
) -> Result<bool> {
    let Some(call) = calls::live_call(&mut *db, call).await? else {
        return Ok(false);
    };
    let (manage, workspace) = (Permission::ManageGuestAccess, Scope::Workspace);
    let manages = match access::allowed(&mut *db, user, manage, &workspace, now).await {
        Ok(_) => true,
        Err(Error::Failure(_)) => false,
        Err(e) => return Err(e),
    };
    let people = calls::people_in(&mut *db, &call.id).await?;
    let is_there = people.iter().any(|(id, guest)| id == user && !guest);
    if !manages && !(is_there && has_linked(&mut *db, user, &call.id).await?) {
        return Ok(false);
    }
    if is_there {
        // They have come through the door of the meeting.
        let channel = call.channel.as_ref();
        return meetings::connects(db, user, channel, Some(&call.id), now).await;
    }
    may_be_in(db, user, &call, now).await
}

/// Whether this member may be in a call themselves: in its channel, and in the meeting that has it.
pub(super) async fn may_be_in(
    db: &mut PgConnection,
    user: &Id,
    call: &CallInfo,
    now: i64,
) -> Result<bool> {
    let channel = call.channel.as_ref();
    if !meetings::connects(&mut *db, user, channel, Some(&call.id), now).await? {
        return Ok(false);
    }
    match meetings::of_call(&mut *db, &call.id).await? {
        Some(meeting) => meetings::is_invited(db, user, &meeting, now).await,
        None => Ok(channel.is_some()),
    }
}

/// Whether this member made a link to a call that nobody has revoked. A bot answers for nobody, also
/// if it brought a link from 1.x.
async fn has_linked(db: &mut PgConnection, user: &Id, call: &Id) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM guest_links l WHERE l.created_by = $1
            AND l.revoked_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM bots b WHERE b.user_id = l.created_by)
            AND (l.channel_id = (SELECT channel_id FROM calls WHERE id = $2)
                OR l.meeting_id = (SELECT id FROM meetings WHERE call_id = $2)))",
    )
    .bind(user.as_str())
    .bind(call.as_str())
    .fetch_one(db)
    .await?)
}

/// The lobby of a call, if this member answers for it.
pub(in crate::meetings) async fn lobby(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    call: &Id,
    now: i64,
) -> Result<Option<Lobby>> {
    if !in_charge(db, user, call, now).await? {
        return Ok(None);
    }
    let rows = sqlx::query(AssertSqlSafe(format!(
        "{} WHERE g.call_id = $1 AND g.status IN ('pending', 'admitted') AND g.expires_at > $2
         ORDER BY g.requested_at, g.id LIMIT 300",
        super::GUEST
    )))
    .bind(call.as_str())
    .bind(now)
    .fetch_all(db)
    .await?;
    let mut lobby = Lobby::default();
    for raw in rows {
        let Guest {
            id,
            link_by,
            name,
            affiliation,
            status,
            requested_at,
            admitted_at,
            expires_at,
            ..
        } = guest(raw)?;
        let list = match status {
            GuestStatus::Pending => &mut lobby.pending,
            _ => &mut lobby.admitted,
        };
        list.push(LobbyGuest {
            name: open(state, &id, &name),
            affiliation: affiliation.map(|text| open(state, &id, &text)),
            guest: id,
            link_by: Some(link_by),
            requested_at,
            admitted_at,
            expires_at,
        });
    }
    Ok(Some(lobby))
}

impl Answer for GetLobby {
    async fn run(self, view: &mut View) -> Result<Option<Lobby>> {
        access::browse(view).await?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_addon(db, Addon::GuestCalls).await?;
        lobby(&state, db, &user, &self.call, now).await
    }
}

/// Finds a guest for a member who answers for them, and locks their link.
async fn answer_for(ctx: &mut Ctx, id: &Id) -> Result<(Guest, links::Link, Id)> {
    let (user, now) = (ctx.user()?, ctx.now);
    access::require_addon(ctx.db(), Addon::GuestCalls).await?;
    let found = find(ctx.db(), id).await?;
    let found = found.ok_or_else(Error::not_found)?;
    let call = found.call.clone().ok_or_else(Error::not_found)?;
    // So that the answer stays true.
    access::hold(ctx.db()).await?;
    if !in_charge(ctx.db(), &user, &call, now).await? {
        // Whoever doesn't answer for a guest isn't told that they exist.
        return Err(Error::not_found());
    }
    let link = links::of_guest(ctx.db(), &found).await?;
    Ok((found, link, call))
}

fn no_longer() -> Error {
    Error::conflict("This guest isn't waiting any more.")
}

/// Whether this member may let a guest with this link into the call of a meeting. Answering for
/// the guests of its channel isn't enough for that.
async fn may_let_in(ctx: &mut Ctx, meeting: &Row, link: &links::Link) -> Result<()> {
    if !meeting.is_live() {
        return Ok(());
    }
    if meeting.invite_only && link.meeting.as_ref() != Some(&meeting.id) {
        return Err(Error::conflict(
            "Only invited people can join this meeting. Give this guest a link to the meeting.",
        ));
    }
    let (user, now) = (ctx.user()?, ctx.now);
    let viewer = meetings::viewer(ctx.db(), &user, now).await?;
    if meeting.locked && !viewer.is_administrator() && !viewer.hosts(meeting) {
        return Err(Error::conflict(
            "The door of this meeting is closed. Ask one of its hosts to let this guest in.",
        ));
    }
    Ok(())
}

impl Handle for AdmitGuest {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        // A meeting comes before its call, and so before everything here.
        let (found, link, call) = answer_for(ctx, &self.guest).await?;
        if !found.waits(now) {
            return Err(no_longer());
        }
        if !link.works(now) {
            return Err(links::unusable());
        }
        if !links::is_backed(ctx.db(), &link, now).await? {
            return Err(Error::conflict(
                "Whoever made this guest's link can't join this call any more. Give the guest \
                 another link.",
            ));
        }
        if let Some(meeting) = &link.meeting {
            let meeting = meetings::lock(ctx.db(), meeting).await?;
            let mut meeting = meeting
                .filter(|meeting| meeting.is_open(now))
                .ok_or_else(no_longer)?;
            match door::room(ctx.db(), &meeting).await? {
                door::Room::Own(own) if own == call => {}
                door::Room::Free(free) if free == call => {
                    // It becomes the meeting's call, so answering for the channel isn't enough.
                    if !meetings::may_join(ctx.db(), &user, &meeting, now).await? {
                        return Err(Error::conflict(
                            "Only people who may join this meeting can let its guests in.",
                        ));
                    }
                    let here = calls::hold_call(ctx, &call, &found.id).await?;
                    let out = door::uninvited(ctx.db(), &meeting, &here, now).await?;
                    if !out.is_empty() {
                        // Letting a guest in must not put others out by accident.
                        return Err(Error::conflict(
                            "Others are in this call who aren't invited. Join the meeting first.",
                        ));
                    }
                    door::claim(ctx, &mut meeting, &call).await?;
                    if meeting.status == MeetingStatus::Scheduled {
                        turn::open(ctx, &mut meeting).await?;
                        turn::plan(ctx, &meeting).await?;
                    }
                }
                // The room that they asked for now belongs to another meeting.
                _ => return Err(no_longer()),
            }
        }
        // Held first: a meeting can take the call over at this very moment.
        calls::hold_call(ctx, &call, &found.id).await?;
        // And its list can have changed until the locks were ours.
        if !in_charge(ctx.db(), &user, &call, now).await? {
            return Err(Error::not_found());
        }
        if let Some(meeting) = meetings::of_call(ctx.db(), &call).await? {
            may_let_in(ctx, &meeting, &link).await?;
        }
        let guests = calls::people_in(ctx.db(), &call).await?;
        if guests.iter().filter(|(_, guest)| *guest).count() >= MAX_GUESTS {
            return Err(Error::conflict("This call can't take more guests."));
        }
        let admitted = sqlx::query(
            "UPDATE guests SET status = 'admitted', admitted_at = $2, admitted_by = $3,
                expires_at = $4 WHERE id = $1 AND status = 'pending'",
        )
        .bind(found.id.as_str())
        .bind(now)
        .bind(user.as_str())
        .bind(now + STAY_MS)
        .execute(ctx.db())
        .await?;
        if admitted.rows_affected() == 0 {
            return Err(no_longer());
        }
        // Imported requests can come without a browser.
        let client = found.client.clone().and_then(Id::new);
        let client = client.unwrap_or_else(|| ctx.new_id());
        let name = open(&state, &found.id, &found.name);
        let decodes = calls::codecs(&found.decodes);
        match calls::seat_guest(ctx, &call, &found.id, &client, &name, decodes).await? {
            Seating::Seated => {}
            Seating::Full => return Err(Error::conflict("This call is full.")),
            Seating::Ended => return Err(no_longer()),
        }
        sqlx::query("UPDATE guest_links SET uses = uses + 1 WHERE id = $1")
            .bind(link.id.as_str())
            .execute(ctx.db())
            .await?;
        lobby_changed(ctx, &call);
        let about = json!({"call": call});
        access::audit(ctx, "guestCall.admit", Some(&found.id), about).await
    }
}

/// Refuses a guest. Returns whether they were still there.
async fn refuse(ctx: &mut Ctx, id: &Id, from: &[&str], to: &str) -> Result<bool> {
    let now = ctx.now;
    let done = sqlx::query(
        "UPDATE guests SET status = $3, refused_at = $4, expires_at = $4
         WHERE id = $1 AND status = ANY($2)",
    )
    .bind(id.as_str())
    .bind(from)
    .bind(to)
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(done.rows_affected() > 0)
}

impl Handle for DenyGuest {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (found, _, call) = answer_for(ctx, &self.guest).await?;
        if refuse(ctx, &found.id, &["pending"], "denied").await? {
            lobby_changed(ctx, &call);
            access::audit(ctx, "guestCall.deny", Some(&found.id), json!({})).await?;
        }
        Ok(())
    }
}

impl Handle for RemoveGuest {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let now = ctx.now;
        let (found, link, call) = answer_for(ctx, &self.guest).await?;
        if !found.waits(now) && !found.is_in(now) {
            return Ok(());
        }
        // The seat first: whoever locks a call locks its guests afterwards.
        calls::unseat_guest(ctx, &found.id, true).await?;
        transcripts::block(ctx, &call, &found.id).await?;
        lock(ctx.db(), &found.id).await?;
        // Leaving the seat has already ended the visit. This says why.
        refuse(ctx, &found.id, &["pending", "admitted", "left"], "removed").await?;
        if let Some(client) = &found.client {
            sqlx::query(
                "INSERT INTO guest_blocks (link_id, client_hash) SELECT $1, $2
                 WHERE (SELECT count(*) FROM guest_blocks WHERE link_id = $1) < $3
                 ON CONFLICT DO NOTHING",
            )
            .bind(link.id.as_str())
            .bind(hash(client))
            .bind(MAX_BLOCKED)
            .execute(ctx.db())
            .await?;
        }
        lobby_changed(ctx, &call);
        access::audit(ctx, "guestCall.remove", Some(&found.id), json!({})).await
    }
}
