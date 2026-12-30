//! Links that let guests knock.
use super::{Guest, hash, host};
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{self, Permission, Scope},
    calls,
    meetings::store as meetings,
    stored_id,
};
use aulora_api::{
    Id,
    access::Addon,
    guests::{
        CreateGuestLink, DEFAULT_LIFE_MS, DEFAULT_USES, GuestLink, GuestLinks, LINK_PREFIX,
        MAX_LABEL, MAX_LIFE_MS, MAX_USES, RevokeGuestLink, well_formed,
    },
};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};

/// Links that work at the same time, for one call and for one member there.
const MAX_LINKS: i64 = 20;
const MAX_LINKS_EACH: i64 = 5;
/// A link outlives its meeting by this much.
const GRACE_MS: i64 = 10 * 60 * 1000;
/// Links that don't work any more, in one answer.
const PAGE: i64 = 20;

#[derive(Clone, Debug)]
pub(super) struct Link {
    pub id: Id,
    /// `None` for the link of a meeting.
    pub channel: Option<Id>,
    pub meeting: Option<Id>,
    pub created_by: Id,
    pub created_at: i64,
    pub expires_at: i64,
    pub max_uses: i32,
    pub uses: i32,
    pub revoked: bool,
    pub label: Option<String>,
}

const LINK: &str = "SELECT l.id, l.channel_id, l.meeting_id, l.created_by, l.created_at,
    l.expires_at, l.max_uses, l.uses, l.revoked_at IS NOT NULL AS revoked, l.label
    FROM guest_links l";

fn link(raw: PgRow) -> Result<Link> {
    let maybe = |column: &str| -> Result<Option<Id>> {
        let value: Option<String> = raw.try_get(column)?;
        value.map(stored_id).transpose()
    };
    Ok(Link {
        id: stored_id(raw.try_get("id")?)?,
        channel: maybe("channel_id")?,
        meeting: maybe("meeting_id")?,
        created_by: stored_id(raw.try_get("created_by")?)?,
        created_at: raw.try_get("created_at")?,
        expires_at: raw.try_get("expires_at")?,
        max_uses: raw.try_get("max_uses")?,
        uses: raw.try_get("uses")?,
        revoked: raw.try_get("revoked")?,
        label: raw.try_get("label")?,
    })
}

impl Link {
    pub fn works(&self, now: i64) -> bool {
        !self.revoked && self.expires_at > now && self.uses < self.max_uses
    }
    fn wire(self, paused: bool) -> GuestLink {
        GuestLink {
            id: self.id,
            created_by: self.created_by,
            created_at: self.created_at,
            expires_at: self.expires_at,
            max_uses: self.max_uses,
            uses: self.uses,
            revoked: self.revoked,
            paused,
            label: self.label,
        }
    }
}

/// Whether whoever made this link may join there themselves. Otherwise somebody who has lost a
/// channel could come back as their own guest.
///
/// It is asked at the door each time, and nothing is stored. So it holds for every way in which
/// somebody can lose a place, and the link works again when they come back. The token of a bot
/// ends for good instead, because it opens what it opens without anybody who answers.
pub(super) async fn is_backed(db: &mut PgConnection, link: &Link, now: i64) -> Result<bool> {
    let maker = &link.created_by;
    if let Some(channel) = &link.channel {
        let call = calls::call_in(&mut *db, channel).await?;
        return meetings::connects(db, maker, Some(channel), call.as_ref(), now).await;
    }
    let Some(meeting) = &link.meeting else {
        return Ok(false);
    };
    match meetings::find(&mut *db, meeting).await? {
        Some(meeting) => meetings::may_join(db, maker, &meeting, now).await,
        None => Ok(false),
    }
}

/// The one answer for every link that can't be used, so that nobody can find out
/// which ones existed.
pub(super) fn unusable() -> Error {
    Error::new(
        aulora_api::Code::NotFound,
        "This guest link isn't available.",
    )
}

/// A link that works, by its code. With `lock` its uses can't change meanwhile.
pub(super) async fn by_code(
    db: &mut PgConnection,
    code: &str,
    now: i64,
    lock: bool,
) -> Result<Link> {
    if !well_formed(code, LINK_PREFIX) {
        return Err(unusable());
    }
    let suffix = if lock { " FOR UPDATE" } else { "" };
    let found = sqlx::query(AssertSqlSafe(format!(
        "{LINK} WHERE l.code_hash = $1{suffix}"
    )))
    .bind(hash(code))
    .fetch_optional(&mut *db)
    .await?;
    let found = found.map(link).transpose()?;
    let found = found.filter(|link| link.works(now)).ok_or_else(unusable)?;
    match is_backed(db, &found, now).await? {
        true => Ok(found),
        false => Err(unusable()),
    }
}

/// The link that a guest came with, locked.
pub(super) async fn of_guest(db: &mut PgConnection, guest: &Guest) -> Result<Link> {
    let found = sqlx::query(AssertSqlSafe(format!("{LINK} WHERE l.id = $1 FOR UPDATE")))
        .bind(guest.link.as_str())
        .fetch_optional(db)
        .await?;
    link(found.ok_or_else(Error::not_found)?)
}

impl Handle for CreateGuestLink {
    async fn run(self, ctx: &mut Ctx) -> Result<GuestLink> {
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        access::require_addon(ctx.db(), Addon::GuestCalls).await?;
        let (create, workspace) = (Permission::CreateGuestLinks, Scope::Workspace);
        access::require(ctx.db(), &user, create, &workspace, now).await?;
        if !well_formed(&self.code, LINK_PREFIX) {
            return Err(Error::invalid("That code isn't random enough."));
        }
        let label = self
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty());
        if label.is_some_and(|label| {
            label.chars().count() > MAX_LABEL || label.chars().any(char::is_control)
        }) {
            return Err(Error::invalid(format!(
                "The label can have at most {MAX_LABEL} characters."
            )));
        }
        let life = self
            .life_ms
            .unwrap_or(DEFAULT_LIFE_MS)
            .clamp(60_000, MAX_LIFE_MS);
        let mut expires_at = now + life;
        match (&self.channel, &self.meeting) {
            (Some(channel), None) => {
                let (connect, scope) = (Permission::Connect, Scope::Channel(channel.clone()));
                access::require(ctx.db(), &user, connect, &scope, now).await?;
            }
            (None, Some(meeting)) => {
                access::require_addon(ctx.db(), Addon::ScheduledCalls).await?;
                let viewer = meetings::viewer(ctx.db(), &user, now).await?;
                let meeting = meetings::find(ctx.db(), meeting).await?;
                let meeting = meeting.ok_or_else(Error::not_found)?;
                meetings::sees(&state, ctx.db(), &viewer, &meeting, now).await?;
                let end = meeting.ends_at() + GRACE_MS;
                if !meeting.is_live() || end <= now {
                    return Err(Error::conflict("This meeting is over."));
                }
                // Seeing it isn't enough. Such a link would let nobody in.
                if !meetings::may_join(ctx.db(), &user, &meeting, now).await? {
                    return Err(Error::new(
                        aulora_api::Code::Denied,
                        "Only people who may join this meeting can invite guests to it.",
                    ));
                }
                expires_at = expires_at.min(end);
            }
            _ => return Err(Error::invalid("Choose a channel or a meeting.")),
        }
        let (channel, meeting) = (self.channel.as_ref(), self.meeting.as_ref());
        // One at a time for each call, so that two together can't pass a limit.
        let place = channel.or(meeting).map(Id::as_str);
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('guests.link:' || $1, 0))")
            .bind(place)
            .execute(ctx.db())
            .await?;
        let (all, own): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE created_by = $3) FROM guest_links
             WHERE (channel_id = $1 OR meeting_id = $2) AND revoked_at IS NULL AND expires_at > $4
                AND uses < max_uses",
        )
        .bind(channel.map(Id::as_str))
        .bind(meeting.map(Id::as_str))
        .bind(user.as_str())
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        if all >= MAX_LINKS || own >= MAX_LINKS_EACH {
            return Err(Error::conflict(
                "There are too many guest links for this call. Revoke one first.",
            ));
        }
        let made = Link {
            id: ctx.new_id(),
            channel: self.channel,
            meeting: self.meeting,
            created_by: user,
            created_at: now,
            expires_at,
            max_uses: self.max_uses.unwrap_or(DEFAULT_USES).clamp(1, MAX_USES),
            uses: 0,
            revoked: false,
            label: label.map(str::to_owned),
        };
        let added = sqlx::query(
            "INSERT INTO guest_links (id, code_hash, channel_id, meeting_id, created_by, created_at,
                expires_at, max_uses, label) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (code_hash) DO NOTHING",
        )
        .bind(made.id.as_str())
        .bind(hash(&self.code))
        .bind(made.channel.as_ref().map(Id::as_str))
        .bind(made.meeting.as_ref().map(Id::as_str))
        .bind(made.created_by.as_str())
        .bind(now)
        .bind(expires_at)
        .bind(made.max_uses)
        .bind(&made.label)
        .execute(ctx.db())
        .await?;
        if added.rows_affected() == 0 {
            return Err(Error::conflict("That code is already in use."));
        }
        let about = json!({"maxUses": made.max_uses, "expiresAt": expires_at});
        access::audit(ctx, "guestCall.createLink", Some(&made.id), about).await?;
        Ok(made.wire(false))
    }
}

impl Handle for RevokeGuestLink {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::require_addon(ctx.db(), Addon::GuestCalls).await?;
        // Whoever manages all links, or made this one and may still make some. Neither has to see
        // where it leads: ending a link opens nothing, and the log names every link.
        let workspace = Scope::Workspace;
        let manage = Permission::ManageGuestAccess;
        let manages = match access::require(ctx.db(), &user, manage, &workspace, now).await {
            Ok(_) => true,
            Err(Error::Failure(_)) => {
                let create = Permission::CreateGuestLinks;
                access::require(ctx.db(), &user, create, &workspace, now).await?;
                false
            }
            Err(e) => return Err(e),
        };
        let done = sqlx::query(
            "UPDATE guest_links SET revoked_at = $2
             WHERE id = $1 AND revoked_at IS NULL AND ($3 OR created_by = $4)",
        )
        .bind(self.link.as_str())
        .bind(now)
        .bind(manages)
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        if done.rows_affected() == 1 {
            return access::audit(ctx, "guestCall.revokeLink", Some(&self.link), json!({})).await;
        }
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM guest_links WHERE id = $1 AND ($2 OR created_by = $3))",
        )
        .bind(self.link.as_str())
        .bind(manages)
        .bind(user.as_str())
        .fetch_one(ctx.db())
        .await?;
        match known {
            true => Ok(()),
            false => Err(Error::not_found()),
        }
    }
}

impl Answer for GuestLinks {
    async fn run(self, view: &mut View) -> Result<Vec<GuestLink>> {
        access::browse(view).await?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_addon(db, Addon::GuestCalls).await?;
        let (channel, meeting, everyone) = match (self.call, self.meeting) {
            (Some(call), None) => {
                let call = calls::live_call(db, &call).await?;
                let call = call.ok_or_else(Error::not_found)?;
                if !host::in_charge(db, &user, &call.id, now).await? {
                    return Err(Error::denied());
                }
                let meeting = meetings::of_call(db, &call.id).await?;
                (call.channel, meeting.map(|meeting| meeting.id), true)
            }
            (None, Some(meeting)) => {
                let viewer = meetings::viewer(db, &user, now).await?;
                let meeting = meetings::find(db, &meeting).await?;
                let meeting = meeting.ok_or_else(Error::not_found)?;
                meetings::sees(&state, db, &viewer, &meeting, now).await?;
                let manages = viewer.has(Permission::ManageGuestAccess)
                    || viewer.has(Permission::ManageScheduledCalls)
                    || meeting.created_by == user;
                // A label often names the guest, so seeing the meeting isn't enough.
                let everyone = manages && meetings::may_join(db, &user, &meeting, now).await?;
                (None, Some(meeting.id), everyone)
            }
            _ => return Err(Error::invalid("Choose a call or a meeting.")),
        };
        let rows = sqlx::query(AssertSqlSafe(format!(
            "{LINK} WHERE (l.channel_id = $1 OR l.meeting_id = $2) AND ($3 OR l.created_by = $4)
             ORDER BY (l.revoked_at IS NULL AND l.expires_at > $5 AND l.uses < l.max_uses) DESC,
                l.created_at DESC, l.id DESC LIMIT $6"
        )))
        .bind(channel.as_ref().map(Id::as_str))
        .bind(meeting.as_ref().map(Id::as_str))
        .bind(everyone)
        .bind(user.as_str())
        .bind(now)
        // The call and its meeting each have their own.
        .bind(2 * MAX_LINKS + PAGE)
        .fetch_all(&mut *db)
        .await?;
        let mut links = Vec::with_capacity(rows.len());
        let mut over = 0;
        for raw in rows {
            let one = link(raw)?;
            let works = one.works(now);
            over += i64::from(!works);
            if over > PAGE {
                break;
            }
            let paused = works && !is_backed(db, &one, now).await?;
            links.push(one.wire(paused));
        }
        Ok(links)
    }
}
