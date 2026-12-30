//! What moderators do to someone in a call, and what happens when anyone's
//! access changes.
use super::{
    CALLS,
    store::{self, Leaving, Row, Who},
    watch,
};
use crate::{
    Answer, Cleanup, Ctx, Error, Handle, Result, State, View,
    access::{self, Member, Permission},
    bots, stored_id,
};
use aulora_api::{
    Code, Id,
    calls::{GetRemoved, RemoveFromCall, Silence},
};
use serde_json::json;
use sqlx::PgConnection;

/// What a moderator wants to do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Power {
    Silence,
    Remove,
}

/// The call and who asks, if they have this power in it. The last one says whether a
/// permission gives it to them, and not only that they host the meeting.
async fn wields(
    state: &State,
    db: &mut PgConnection,
    actor: &Id,
    now: i64,
    call: &Id,
    power: Power,
) -> Result<(Row, Member, bool)> {
    let (found, member) = store::reach_as(state, &mut *db, actor, now, call).await?;
    // Letting somebody in again needs no rank. So whoever was put out would do that for
    // themselves, or have their bot do it.
    if store::is_out(&mut *db, &found.id, actor).await? {
        return Err(store::put_out());
    }
    let held = match power {
        Power::Silence => member.has(Permission::ModerateAudio),
        // Whoever may end the call for everyone may end it for one person.
        Power::Remove => member.permissions.ends_calls(),
    };
    // The host of a meeting runs it without any permission.
    if !held && !watch::hosted(state, &mut *db, &found, actor, now).await? {
        return Err(Error::denied());
    }
    if member.channel_kind().is_some_and(|kind| kind.is_direct()) {
        return Err(Error::invalid("A conversation has no moderators."));
    }
    Ok((found, member, held))
}

/// Checks the moderator, then locks the call. `None` if it has ended. Taking
/// something back needs no rank.
async fn moderate(
    ctx: &mut Ctx,
    call: &Id,
    user: &Id,
    power: Power,
    imposing: bool,
) -> Result<Option<Row>> {
    let (state, actor, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    access::hold(ctx.db()).await?;
    let (found, member, held) = wields(&state, ctx.db(), &actor, now, call, power).await?;
    let seat = store::seat_of(ctx.db(), user).await?;
    let guest = seat.is_some_and(|seat| seat.is_guest() && seat.call == *call);
    if imposing && !guest {
        // Someone without access has no seat to act on.
        let scope = found.scope();
        let target = access::allowed(ctx.db(), user, Permission::Connect, &scope, now).await?;
        let above = match held {
            true => !member.outranks(&target),
            // Being a host is no rank. It gives way to anyone's higher role.
            false => {
                target.permissions.contains(Permission::Administrator)
                    || target.outranks(&member)
                    || actor == *user
            }
        };
        if above {
            return Err(Error::new(
                Code::Denied,
                "Their highest role isn't below yours.",
            ));
        }
    }
    let row = store::lock(ctx.db(), call).await?;
    Ok(row.filter(|row| !row.over()))
}

async fn note(ctx: &mut Ctx, call: &Row, user: &Id, silenced: bool, removed: bool) -> Result<()> {
    sqlx::query(
        "INSERT INTO call_limits (call_id, user_id, silenced, removed) VALUES ($1, $2, $3, $4)
         ON CONFLICT (call_id, user_id) DO UPDATE SET silenced = $3, removed = $4",
    )
    .bind(call.id.as_str())
    .bind(user.as_str())
    .bind(silenced)
    .bind(removed)
    .execute(ctx.db())
    .await?;
    Ok(())
}

impl Handle for Silence {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let power = Power::Silence;
        let call = moderate(ctx, &self.call, &self.user, power, self.silenced).await?;
        let mut call = call.ok_or_else(Error::not_found)?;
        let (silenced, removed) = store::limits(ctx.db(), &call.id, &self.user).await?;
        let seat = store::seat_of(ctx.db(), &self.user).await?;
        let seat = seat.filter(|seat| seat.call == call.id);
        // Only someone who is here, or who left while they were silenced.
        if seat.is_none() && !silenced {
            return Err(Error::not_found());
        }
        if silenced == self.silenced {
            return Ok(());
        }
        note(ctx, &call, &self.user, self.silenced, removed).await?;
        if let Some(seat) = seat {
            let (state, now) = (ctx.state.clone(), ctx.now);
            let rights = store::rights(&state, ctx.db(), &call, Who::of(&seat), now).await?;
            store::limit(ctx, &mut call, &seat, rights).await?;
        }
        store::save(ctx, &mut call).await?;
        let about = json!({
            "call": call.id, "channel": call.channel, "silenced": self.silenced,
        });
        access::audit(ctx, "call.silence", Some(&self.user), about).await
    }
}

impl Handle for RemoveFromCall {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let power = Power::Remove;
        let call = moderate(ctx, &self.call, &self.user, power, self.removed).await?;
        let mut call = call.ok_or_else(Error::not_found)?;
        let (silenced, removed) = store::limits(ctx.db(), &call.id, &self.user).await?;
        if removed == self.removed {
            return Ok(());
        }
        let seat = store::seat_of(ctx.db(), &self.user).await?;
        let seat = seat.filter(|seat| seat.call == call.id);
        if self.removed && seat.is_none() {
            return Err(Error::not_found());
        }
        note(ctx, &call, &self.user, silenced, self.removed).await?;
        if let Some(seat) = seat {
            store::vacate(ctx, &mut call, &seat, Leaving::Barred).await?;
            store::settle(ctx, &mut call).await?;
        }
        // Also for someone who is let in again and isn't here yet: they and the others see
        // it at once.
        store::save(ctx, &mut call).await?;
        // The guests whom they let in go too, see `Cleanup::access` of meetings, and the bots that
        // they hold.
        ctx.access_changed(Some(&self.user));
        for bot in bots::held_by(ctx.db(), &self.user).await? {
            ctx.access_changed(Some(&bot));
        }
        let about = json!({
            "call": call.id, "channel": call.channel, "removed": self.removed,
        });
        access::audit(ctx, "call.remove", Some(&self.user), about).await
    }
}

impl Answer for GetRemoved {
    async fn run(self, view: &mut View) -> Result<Vec<Id>> {
        let (state, actor, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let power = Power::Remove;
        let (call, ..) = wields(&state, view.db(), &actor, now, &self.call, power).await?;
        if call.over() {
            return Ok(Vec::new());
        }
        // Guests have no row in `users`.
        let users: Vec<String> = sqlx::query_scalar(
            "SELECT l.user_id FROM call_limits l JOIN users u ON u.id = l.user_id
             WHERE l.call_id = $1 AND l.removed ORDER BY l.user_id",
        )
        .bind(call.id.as_str())
        .fetch_all(view.db())
        .await?;
        users.into_iter().map(stored_id).collect()
    }
}

/// Compares every seat and ring of a call, or those of one person, with what
/// they may do now. Returns whether anything had to change.
pub(super) async fn recheck(ctx: &mut Ctx, call: &mut Row, only: Option<&Id>) -> Result<bool> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let asked = |user: &Id| only.is_none_or(|only| only == user);
    let mut changed = false;
    for seat in store::seats(ctx.db(), &[&call.id]).await? {
        if !asked(&seat.user) {
            continue;
        }
        match store::rights(&state, ctx.db(), call, Who::of(&seat), now).await {
            Ok(rights) => changed |= store::limit(ctx, call, &seat, rights).await?,
            Err(Error::Failure(_)) => {
                store::vacate(ctx, call, &seat, Leaving::Barred).await?;
                changed = true;
            }
            Err(e) => return Err(e),
        }
    }
    for (_, user) in store::ringing(ctx.db(), &[&call.id]).await? {
        if !asked(&user) {
            continue;
        }
        match store::rights(&state, ctx.db(), call, Who::Member(&user), now).await {
            Ok(_) => {}
            Err(Error::Failure(_)) => {
                changed |= store::stop_ringing(ctx, call, &user, "missed").await?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(changed)
}

/// Ends seats together with the sign-in, membership or permission behind them.
pub(super) struct Endings;

impl Endings {
    pub async fn check(ctx: &mut Ctx, call: &Id, only: Option<&Id>) -> Result<()> {
        let call = store::lock(ctx.db(), call).await?;
        let Some(mut call) = call.filter(|call| !call.over()) else {
            return Ok(());
        };
        if recheck(ctx, &mut call, only).await? {
            store::settle(ctx, &mut call).await?;
            store::save(ctx, &mut call).await?;
        }
        Ok(())
    }
}

impl Cleanup for Endings {
    async fn sessions(ctx: &mut Ctx, user: &Id, sessions: &[Id]) -> Result<()> {
        let Some(seat) = store::seat_of(ctx.db(), user).await? else {
            return Ok(());
        };
        let call = store::lock(ctx.db(), &seat.call).await?;
        // It may have changed until the lock was ours.
        let seat = store::seat_of(ctx.db(), user).await?;
        let (Some(mut call), Some(seat)) = (call, seat) else {
            return Ok(());
        };
        let ended = sessions
            .iter()
            .any(|id| seat.session.as_deref() == Some(id.as_str()));
        if ended && seat.call == call.id {
            store::vacate(ctx, &mut call, &seat, Leaving::Barred).await?;
            store::settle(ctx, &mut call).await?;
            store::save(ctx, &mut call).await?;
        }
        Ok(())
    }

    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        for sql in [
            "DELETE FROM call_rings WHERE user_id = $1",
            "DELETE FROM call_limits WHERE user_id = $1",
        ] {
            sqlx::query(sql)
                .bind(user.as_str())
                .execute(ctx.db())
                .await?;
        }
        Ok(())
    }

    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        // Usually nobody is in a call, and this one query is all.
        if store::live(ctx.db()).await?.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT call_id FROM call_seats WHERE $1::text IS NULL OR user_id = $1
             UNION SELECT call_id FROM call_rings
             WHERE state = 'ringing' AND ($1::text IS NULL OR user_id = $1)",
        )
        .bind(user.map(Id::as_str))
        .fetch_all(ctx.db())
        .await?;
        let mut ids = ids.into_iter().map(stored_id).collect::<Result<Vec<_>>>()?;
        // Everyone locks calls in this order.
        ids.sort();
        for id in &ids {
            Self::check(ctx, id, user).await?;
        }
        // People may now see calls that they didn't see before, and the reverse.
        ctx.emit(CALLS, "calls", json!({"user": user}));
        Ok(())
    }
}
