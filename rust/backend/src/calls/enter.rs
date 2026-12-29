//! Starting, answering and joining, which all end in one seat.
use super::{
    room_name,
    store::{self, Leaving, Row, Seat, Who},
    stream, watch,
    watch::CallMoment,
};
use crate::{
    Ctx, Error, Handle, Result,
    access::{self, Permission, Scope},
    limit,
};
use aulora_api::{
    Code, Id,
    access::ChannelKind,
    calls::{CallKind, CallStatus, Entry, JoinCall, Media, Rights, StartCall, VideoCodec},
};
use std::collections::HashSet;

const TRIES: usize = 5;
/// Calls that ring: so many at once, and then so many in a minute. Beyond that a call still
/// starts, and rings nobody.
const RINGS: u32 = 10;
const RINGS_PER_MINUTE: u32 = 3;

/// Who enters, and with what.
pub(super) struct Arriving {
    /// The account, or a guest's session.
    pub user: Id,
    pub client: Id,
    /// The sign-in, which a guest doesn't have.
    pub session: Option<Id>,
    /// Sealed, and only for a guest.
    pub guest_name: Option<String>,
    /// The most people that a call may have.
    pub room_for: usize,
    pub decodes: Vec<VideoCodec>,
}

impl Arriving {
    fn who(&self) -> Who<'_> {
        match self.guest_name {
            Some(_) => Who::Guest(&self.user),
            None => Who::Member(&self.user),
        }
    }
}

/// A call that doesn't exist yet.
pub(super) struct Opening<'a> {
    pub id: Id,
    pub channel: Option<&'a Id>,
    pub kind: CallKind,
    /// Whom to ring, if anyone. `Some(None)` is everyone in the conversation.
    pub ring: Option<Option<&'a [Id]>>,
}

pub(super) enum Arrival {
    Welcome(Arriving),
    /// Another client has the seat.
    Elsewhere(Entry),
}

/// Reads the caller's seat, once nobody else can enter on their behalf.
pub(super) async fn arrive(
    ctx: &mut Ctx,
    client: &Id,
    takeover: bool,
    decodes: &[VideoCodec],
) -> Result<Arrival> {
    let (user, session) = {
        let caller = ctx.caller()?;
        (caller.user.clone(), caller.session.clone())
    };
    store::person(ctx.db(), &user).await?;
    if let Some(seat) = store::seat_of(ctx.db(), &user).await?
        && seat.client != *client
        && !takeover
    {
        let other = store::find(ctx.db(), &seat.call).await?;
        return Ok(Arrival::Elsewhere(Entry::Elsewhere {
            call: seat.call,
            channel: other.and_then(|call| call.channel),
        }));
    }
    let settings = access::settings(ctx.db()).await?;
    Ok(Arrival::Welcome(Arriving {
        user,
        client: client.clone(),
        session: Some(session),
        guest_name: None,
        room_for: settings.max_call_participants as usize,
        decodes: decodes.to_vec(),
    }))
}

/// Locks this call and the one that the person is leaving for it.
async fn lock_both(ctx: &mut Ctx, call: &Id, who: &Arriving) -> Result<(Option<Row>, Option<Row>)> {
    let old = store::seat_of(ctx.db(), &who.user).await?;
    let old = old.map(|seat| seat.call).filter(|id| id != call);
    let Some(old) = old else {
        return Ok((store::lock(ctx.db(), call).await?, None));
    };
    if *call < old {
        let call = store::lock(ctx.db(), call).await?;
        return Ok((call, store::lock(ctx.db(), &old).await?));
    }
    let old = store::lock(ctx.db(), &old).await?;
    Ok((store::lock(ctx.db(), call).await?, old))
}

/// Takes the person out of the call that they were in.
async fn move_out(ctx: &mut Ctx, who: &Arriving, old: Option<Row>) -> Result<()> {
    let Some(mut old) = old else {
        return Ok(());
    };
    // Someone may have put them out since the first look.
    let seat = store::seat_of(ctx.db(), &who.user).await?;
    if let Some(seat) = seat.filter(|seat| seat.call == old.id) {
        store::vacate(ctx, &mut old, &seat, Leaving::Free).await?;
        store::settle(ctx, &mut old).await?;
        store::save(ctx, &mut old).await?;
    }
    Ok(())
}

/// Gives the person a new seat. If they have one here, that one ends, also on
/// the same client: a client that enters again has lost its connection.
async fn sit(
    ctx: &mut Ctx,
    call: &mut Row,
    who: &Arriving,
    here: Option<&Seat>,
    rights: Rights,
) -> Result<i64> {
    call.last_seat += 1;
    let mut media = Media::default();
    if let Some(here) = here {
        let room = call.room.clone();
        store::evict(ctx, &room, &here.identity(), Leaving::Free).await?;
        if here.client == who.client {
            // As quiet as before. Pictures were of the connection that is gone.
            media.muted = here.media.muted;
            media.deafened = here.media.deafened;
        }
        if call.sharer.as_ref() == Some(&who.user) {
            call.sharer = None;
        }
    }
    media.muted |= !rights.speak;
    let seat = Seat {
        call: call.id.clone(),
        user: who.user.clone(),
        client: who.client.clone(),
        session: who.session.as_ref().map(Id::to_string),
        generation: call.last_seat,
        joined_at: here.map_or(ctx.now, |seat| seat.joined_at),
        media,
        rights,
        // Until LiveKit has seen it.
        missing_since: Some(ctx.now),
        reported_at: None,
        renew_at: None,
        key: here.map_or_else(|| ctx.new_id(), |seat| seat.key.clone()),
        guest_name: who.guest_name.clone(),
        // Also on the same client, which may be a newer one by now.
        decodes: who.decodes.clone(),
        share: None,
    };
    store::put_seat(ctx.db(), &seat).await?;
    if here.is_none() {
        watch::tell(ctx, call, CallMoment::Joined(who.user.clone())).await?;
    }
    Ok(seat.generation)
}

/// Enters an existing call. `None` if it has ended.
pub(super) async fn join(ctx: &mut Ctx, id: &Id, who: &Arriving) -> Result<Option<Entry>> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let (call, old) = lock_both(ctx, id, who).await?;
    let Some(mut call) = call else {
        return Ok(None);
    };
    if store::is_over(ctx, &mut call).await? {
        return Ok(None);
    }
    // Everything that can refuse comes before the first change.
    let rights = store::rights(&state, ctx.db(), &call, who.who(), now).await?;
    let seats = store::seats(ctx.db(), &[&call.id]).await?;
    let here = seats.iter().find(|seat| seat.user == who.user);
    if here.is_none() && seats.len() >= who.room_for {
        return Ok(Some(Entry::Full));
    }
    move_out(ctx, who, old).await?;
    if here.is_none() {
        // Somebody has let them in again.
        sqlx::query(
            "UPDATE call_limits SET displaced = false
             WHERE call_id = $1 AND user_id = $2 AND displaced",
        )
        .bind(call.id.as_str())
        .bind(who.user.as_str())
        .execute(ctx.db())
        .await?;
    }
    let generation = sit(ctx, &mut call, who, here, rights).await?;
    let rung = ["ringing", "quiet", "declined", "missed"];
    let was_ringing = store::ringing(ctx.db(), &[&call.id]).await?;
    let user = Some(&who.user);
    store::set_rings(ctx.db(), &call.id, user, &rung, "answered").await?;
    let mut stopped: Vec<Id> = Vec::new();
    // Whoever started it can come back without answering for the others.
    if call.status == CallStatus::Ringing && seats.iter().any(|seat| seat.user != who.user) {
        call.status = CallStatus::Active;
        store::set_rings(ctx.db(), &call.id, None, &["ringing"], "quiet").await?;
        stopped.extend(was_ringing.into_iter().map(|(_, user)| user));
    }
    if !stopped.is_empty() {
        watch::tell(ctx, &call, CallMoment::RingStopped(stopped)).await?;
    }
    store::settle(ctx, &mut call).await?;
    store::save(ctx, &mut call).await?;
    Ok(Some(entered(ctx, call, who, generation, false).await?))
}

async fn entered(
    ctx: &mut Ctx,
    call: Row,
    who: &Arriving,
    generation: i64,
    created: bool,
) -> Result<Entry> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let call = stream::one(&state, ctx.db(), call, &who.user, now).await?;
    Ok(Entry::Joined {
        call: Box::new(call),
        generation,
        created,
    })
}

/// Whom a new call in a conversation rings: those of its people who were asked
/// for and who could answer. Nobody if its initiator has called too often.
async fn ring(ctx: &mut Ctx, call: &mut Row, asked: Option<&[Id]>) -> Result<Vec<Id>> {
    let Some(channel) = &call.channel else {
        return Ok(Vec::new());
    };
    let (state, now) = (ctx.state.clone(), ctx.now);
    let asked: Option<HashSet<&Id>> = asked.map(|ids| ids.iter().collect());
    let mut rung = Vec::new();
    for user in access::viewers_of(ctx.db(), channel, now).await? {
        if user == call.initiator || asked.as_ref().is_some_and(|ids| !ids.contains(&user)) {
            continue;
        }
        match store::rights(&state, ctx.db(), call, Who::Member(&user), now).await {
            Ok(_) => rung.push(user),
            Err(Error::Failure(_)) => {}
            Err(e) => return Err(e),
        }
    }
    if !rung.is_empty() && !may_ring(ctx, &call.initiator).await? {
        call.unrung = true;
        return Ok(Vec::new());
    }
    for user in &rung {
        sqlx::query("INSERT INTO call_rings (call_id, user_id, state) VALUES ($1, $2, 'ringing')")
            .bind(call.id.as_str())
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
    }
    Ok(rung)
}

/// Nobody can make other people's phones ring without an end. A call that rings nobody isn't
/// counted.
async fn may_ring(ctx: &mut Ctx, user: &Id) -> Result<bool> {
    let (now, key) = (ctx.now, format!("calls.ring:{user}"));
    match limit::take(ctx.db(), now, &key, RINGS, RINGS_PER_MINUTE).await {
        Ok(()) => Ok(true),
        Err(Error::Failure(failure)) if failure.code == Code::RateLimited => Ok(false),
        Err(other) => Err(other),
    }
}

/// Starts a call where there is none. `None` if someone else was faster.
pub(super) async fn create(
    ctx: &mut Ctx,
    opening: &Opening<'_>,
    who: &Arriving,
) -> Result<Option<Entry>> {
    let (state, now, id) = (ctx.state.clone(), ctx.now, &opening.id);
    let room = room_name(ctx.db(), id, 1).await?;
    // Waits for another start in this channel to commit, and then does nothing.
    let created = sqlx::query(
        "INSERT INTO calls (id, channel_id, kind, status, initiator, started_at, room, checked_at)
         VALUES ($1, $2, $3, 'active', $4, $5, $6, $5)
         ON CONFLICT (channel_id) WHERE status <> 'ended' DO NOTHING",
    )
    .bind(id.as_str())
    .bind(opening.channel.map(Id::as_str))
    .bind(store::kind_name(opening.kind))
    .bind(who.user.as_str())
    .bind(now)
    .bind(room)
    .execute(ctx.db())
    .await?;
    if created.rows_affected() == 0 {
        return Ok(None);
    }
    let (call, old) = lock_both(ctx, id, who).await?;
    let mut call = call.ok_or_else(Error::not_found)?;
    let rights = store::rights(&state, ctx.db(), &call, who.who(), now).await?;
    move_out(ctx, who, old).await?;
    watch::tell(ctx, &call, CallMoment::Started).await?;
    let generation = sit(ctx, &mut call, who, None, rights).await?;
    if let Some(asked) = opening.ring {
        let rung = ring(ctx, &mut call, asked).await?;
        if !rung.is_empty() {
            call.status = CallStatus::Ringing;
            watch::tell(ctx, &call, CallMoment::Ringing(rung)).await?;
        }
    }
    store::settle(ctx, &mut call).await?;
    store::save(ctx, &mut call).await?;
    Ok(Some(entered(ctx, call, who, generation, true).await?))
}

pub(super) async fn is_off(ctx: &mut Ctx, kind: CallKind) -> Result<bool> {
    let settings = access::settings(ctx.db()).await?;
    Ok(!store::available(&ctx.state, &settings, kind))
}

impl Handle for StartCall {
    async fn run(self, ctx: &mut Ctx) -> Result<Entry> {
        let (user, now) = (ctx.user()?, ctx.now);
        let scope = Scope::Channel(self.channel.clone());
        let member = access::require(ctx.db(), &user, Permission::Connect, &scope, now).await?;
        let kind = member.channel_kind();
        let direct = kind.is_some_and(ChannelKind::is_direct);
        if !direct && kind != Some(ChannelKind::Voice) {
            return Err(Error::invalid(
                "Calls are only available in voice channels and conversations.",
            ));
        }
        if is_off(ctx, self.kind).await? {
            return Ok(Entry::Off);
        }
        let who = match arrive(ctx, &self.client, self.takeover, &self.decodes).await? {
            Arrival::Welcome(who) => who,
            Arrival::Elsewhere(entry) => return Ok(entry),
        };
        for _ in 0..TRIES {
            let entry = match store::live_in(ctx.db(), &self.channel).await? {
                Some(id) => join(ctx, &id, &who).await?,
                None => {
                    let opening = Opening {
                        id: ctx.new_id(),
                        channel: Some(&self.channel),
                        kind: self.kind,
                        ring: direct.then_some(self.ring.as_deref()),
                    };
                    create(ctx, &opening, &who).await?
                }
            };
            if let Some(entry) = entry {
                return Ok(entry);
            }
        }
        Err(Error::conflict("This call keeps changing. Try again."))
    }
}

impl Handle for JoinCall {
    async fn run(self, ctx: &mut Ctx) -> Result<Entry> {
        let (call, _) = store::reach(ctx, &self.call).await?;
        if call.over() {
            return Ok(Entry::Ended);
        }
        if is_off(ctx, call.kind).await? {
            return Ok(Entry::Off);
        }
        let who = match arrive(ctx, &self.client, self.takeover, &self.decodes).await? {
            Arrival::Welcome(who) => who,
            Arrival::Elsewhere(entry) => return Ok(entry),
        };
        let entry = join(ctx, &self.call, &who).await?;
        Ok(entry.unwrap_or(Entry::Ended))
    }
}
