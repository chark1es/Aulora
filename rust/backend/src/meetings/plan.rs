//! Planning, changing and cancelling meetings, and the copies in people's own
//! calendars.
use super::{
    MeetingCopy, MeetingMoment, STREAM, guests,
    store::{self, Invited, Row},
    turn, watch,
};
use crate::{
    Ctx, Error, Handle, Result, State,
    access::{self, Member, Permission, Scope},
    calls,
    seen::{check_list, check_seen, check_text},
};
use aulora_api::{
    Code, Id,
    access::{Addon, ChannelKind},
    meetings::{
        CancelMeeting, CopyMeeting, CreateMeeting, DEFAULT_LEAD, LockMeeting, MAX_AHEAD_MS,
        MAX_DESCRIPTION, MAX_DURATION, MAX_LEAD, MAX_PEOPLE, MAX_ROLES, MAX_TITLE, MIN_DURATION,
        MeetingStatus, NoteOfMeeting, UpdateMeeting,
    },
    notes::CreateNote,
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::BTreeSet;

/// A start may lie this far in the past, for the time that filling in takes.
const TOLERANCE_MS: i64 = 60_000;
const MAX_UPCOMING: i64 = 200;
const MAX_UPCOMING_EACH: i64 = 50;

pub(super) fn changed(ctx: &mut Ctx, meeting: &Id) {
    ctx.emit(STREAM, "meeting", json!({"id": meeting}));
    ctx.guests_look(meeting);
}

/// Text that people typed: trimmed, and not too long.
fn text(value: &str, what: &str, max: usize) -> Result<String> {
    let value = value.trim();
    if value.chars().count() > max {
        return Err(Error::invalid(format!(
            "{what} can have at most {max} characters."
        )));
    }
    if value.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Error::invalid(format!(
            "{what} has characters that can't be shown."
        )));
    }
    Ok(value.into())
}

fn title(value: &str) -> Result<String> {
    let value = text(value, "The title", MAX_TITLE)?;
    if value.is_empty() || value.contains('\n') {
        return Err(Error::invalid("The title needs one line of text."));
    }
    Ok(value)
}

fn check_start(starts_at: i64, now: i64) -> Result<()> {
    if starts_at < now - TOLERANCE_MS {
        return Err(Error::invalid("The start has to be in the future."));
    }
    if starts_at > now + MAX_AHEAD_MS {
        return Err(Error::invalid("The start has to be within a year."));
    }
    Ok(())
}

fn check_duration(minutes: Option<i64>) -> Result<()> {
    match minutes {
        Some(minutes) if !(MIN_DURATION..=MAX_DURATION).contains(&minutes) => Err(Error::invalid(
            format!("A meeting lasts from {MIN_DURATION} to {MAX_DURATION} minutes."),
        )),
        _ => Ok(()),
    }
}

/// A member who may plan meetings. Whoever manages all of them may too.
async fn planner(ctx: &mut Ctx) -> Result<Member> {
    let (user, now, scope) = (ctx.user()?, ctx.now, Scope::Workspace);
    let plan = Permission::ScheduleCalls;
    match access::require(ctx.db(), &user, plan, &scope, now).await {
        Err(e) if e.code() == Code::Denied => {
            let manage = Permission::ManageScheduledCalls;
            access::require(ctx.db(), &user, manage, &scope, now).await
        }
        found => found,
    }
}

/// Locks a meeting for one of its hosts.
pub(super) async fn host(ctx: &mut Ctx, id: &Id) -> Result<Row> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    access::require_addon(ctx.db(), Addon::ScheduledCalls).await?;
    planner_or_hidden(ctx, id).await?;
    let meeting = store::lock(ctx.db(), id).await?;
    let meeting = meeting.ok_or_else(Error::not_found)?;
    let viewer = store::viewer(ctx.db(), &user, now).await?;
    if !viewer.hosts(&meeting) {
        store::sees(&state, ctx.db(), &viewer, &meeting, now).await?;
        return Err(Error::denied());
    }
    Ok(meeting)
}

/// Takes the policy lock, and tells nobody more than they can see.
async fn planner_or_hidden(ctx: &mut Ctx, id: &Id) -> Result<()> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    let Err(refused) = planner(ctx).await else {
        return Ok(());
    };
    let viewer = store::viewer(ctx.db(), &user, now).await?;
    let meeting = store::find(ctx.db(), id).await?;
    let meeting = meeting.ok_or_else(Error::not_found)?;
    store::sees(&state, ctx.db(), &viewer, &meeting, now).await?;
    Err(refused)
}

async fn check_invited(db: &mut PgConnection, invited: &Invited) -> Result<()> {
    if invited.people.len() > MAX_PEOPLE || invited.roles.len() > MAX_ROLES {
        return Err(Error::invalid("That's too many invitations."));
    }
    let ids = |list: &[Id]| {
        list.iter()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let (people, roles): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM members WHERE user_id = ANY($1) AND bot_grants IS NULL),
            (SELECT count(*) FROM roles WHERE id = ANY($2))",
    )
    .bind(ids(&invited.people))
    .bind(ids(&invited.roles))
    .fetch_one(db)
    .await?;
    if people != invited.people.len() as i64 {
        return Err(Error::invalid("Only members can be invited, and no bots."));
    }
    if roles != invited.roles.len() as i64 {
        return Err(Error::invalid("One of the roles doesn't exist any more."));
    }
    Ok(())
}

fn list(people: Vec<Id>, roles: Vec<Id>) -> Invited {
    let unique = |ids: Vec<Id>| {
        ids.into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    Invited {
        people: unique(people),
        roles: unique(roles),
    }
}

async fn put_invited(db: &mut PgConnection, meeting: &Id, invited: &Invited) -> Result<()> {
    for sql in [
        "DELETE FROM meeting_people WHERE meeting_id = $1",
        "DELETE FROM meeting_roles WHERE meeting_id = $1",
    ] {
        sqlx::query(sql)
            .bind(meeting.as_str())
            .execute(&mut *db)
            .await?;
    }
    for (sql, ids) in [
        (
            "INSERT INTO meeting_people SELECT $1, unnest($2::text[])",
            &invited.people,
        ),
        (
            "INSERT INTO meeting_roles SELECT $1, unnest($2::text[])",
            &invited.roles,
        ),
    ] {
        let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
        sqlx::query(sql)
            .bind(meeting.as_str())
            .bind(ids)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

/// Whom a meeting concerns by name: whoever planned it, those on its list, the
/// holders of its roles, and everyone in its conversation. An open meeting in a
/// voice channel concerns nobody else by name.
pub(super) async fn concerned(
    db: &mut PgConnection,
    meeting: &Row,
    but: Option<&Id>,
) -> Result<Vec<Id>> {
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM members WHERE bot_grants IS NULL AND user_id IS DISTINCT FROM $3
         AND (user_id = $2
            OR user_id IN (SELECT user_id FROM meeting_people WHERE meeting_id = $1)
            OR user_id IN (SELECT r.user_id FROM member_roles r JOIN meeting_roles i
                ON i.role_id = r.role_id WHERE i.meeting_id = $1)
            OR EXISTS (SELECT 1 FROM meeting_roles WHERE meeting_id = $1 AND role_id = 'everyone')
            OR user_id IN (SELECT m.user_id FROM channel_members m JOIN channels c
                ON c.id = m.channel_id WHERE c.id = $4 AND c.dm_key IS NOT NULL AND NOT $5))
         ORDER BY user_id",
    )
    .bind(meeting.id.as_str())
    .bind(meeting.created_by.as_str())
    .bind(but.map(Id::as_str))
    .bind(meeting.channel.as_ref().map(Id::as_str))
    .bind(meeting.invite_only)
    .fetch_all(db)
    .await?;
    users.into_iter().map(crate::stored_id).collect()
}

impl Handle for CreateMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        access::require_addon(ctx.db(), Addon::ScheduledCalls).await?;
        planner(ctx).await?;
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        let name = title(&self.title)?;
        let description = text(&self.description, "The description", MAX_DESCRIPTION)?;
        check_start(self.starts_at, now)?;
        check_duration(self.duration_minutes)?;
        let mut invited = list(self.people, self.roles);
        let mut invite_only = self.invite_only;
        match &self.channel {
            Some(channel) => {
                let scope = Scope::Channel(channel.clone());
                let connect = Permission::Connect;
                let member = access::require(ctx.db(), &user, connect, &scope, now).await?;
                let kind = member.channel_kind();
                if !kind.is_some_and(|kind| kind.is_direct() || kind == ChannelKind::Voice) {
                    return Err(Error::invalid(
                        "Calls are only available in voice channels and conversations.",
                    ));
                }
                if !invite_only {
                    // As in 1.x, everyone who may join the channel may come.
                    invited = Invited::default();
                }
            }
            None if invited == Invited::default() => {
                return Err(Error::invalid("Invite at least one person or role."));
            }
            None => invite_only = true,
        }
        check_invited(ctx.db(), &invited).await?;
        // One at a time, so that two together can't pass a limit.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('meetings.create', 0))")
            .execute(ctx.db())
            .await?;
        let (all, own): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE created_by = $2) FROM meetings
             WHERE status IN ('scheduled', 'open') AND starts_at > $1",
        )
        .bind(now)
        .bind(user.as_str())
        .fetch_one(ctx.db())
        .await?;
        if all >= MAX_UPCOMING || own >= MAX_UPCOMING_EACH {
            let whose = match own >= MAX_UPCOMING_EACH {
                true => format!("You have {MAX_UPCOMING_EACH}"),
                false => format!("This workspace has {MAX_UPCOMING}"),
            };
            return Err(Error::conflict(format!(
                "{whose} meetings planned, which is the most."
            )));
        }
        let id = ctx.new_id();
        let lead = self.lead_minutes.unwrap_or(DEFAULT_LEAD).clamp(0, MAX_LEAD);
        let sealed = match description.is_empty() {
            true => None,
            false => Some(store::seal(&state, &id, &description)?),
        };
        sqlx::query(
            "INSERT INTO meetings (id, title, description, starts_at, duration_minutes,
                lead_minutes, channel_id, invite_only, created_by, status, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'scheduled', $10, $10)",
        )
        .bind(id.as_str())
        .bind(store::seal(&state, &id, &name)?)
        .bind(sealed)
        .bind(self.starts_at)
        .bind(self.duration_minutes)
        .bind(lead)
        .bind(self.channel.as_ref().map(Id::as_str))
        .bind(invite_only)
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        put_invited(ctx.db(), &id, &invited).await?;
        let meeting = store::find(ctx.db(), &id).await?;
        let meeting = meeting.ok_or_else(Error::not_found)?;
        turn::plan(ctx, &meeting).await?;
        changed(ctx, &id);
        let people = concerned(ctx.db(), &meeting, Some(&user)).await?;
        watch::tell(ctx, &meeting, MeetingMoment::Planned { people }).await?;
        let about = json!({"startsAt": self.starts_at, "leadMinutes": lead});
        access::audit(ctx, "scheduledCall.create", Some(&id), about).await?;
        Ok(id)
    }
}

impl Handle for NoteOfMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        let (view, scope) = (Permission::ViewNotes, Scope::Workspace);
        access::require(ctx.db(), &user, view, &scope, now).await?;
        access::require_addon(ctx.db(), Addon::ScheduledCalls).await?;
        access::require_addon(ctx.db(), Addon::Notes).await?;
        // Locked, so that two at once don't make two notes.
        let meeting = store::lock(ctx.db(), &self.meeting).await?;
        let meeting = meeting.ok_or_else(Error::not_found)?;
        let viewer = store::viewer(ctx.db(), &user, now).await?;
        let seen = store::sees(&state, ctx.db(), &viewer, &meeting, now).await?;
        if let Some(note) = meeting.note {
            return Ok(note);
        }
        let title = match seen.title.is_empty() {
            true => "Meeting".into(),
            false => seen.title,
        };
        let note = CreateNote {
            title,
            body: String::new(),
            folder: None,
            tags: Vec::new(),
        };
        let note = note.run(ctx).await?;
        sqlx::query("UPDATE meetings SET note_id = $2 WHERE id = $1")
            .bind(meeting.id.as_str())
            .bind(note.as_str())
            .execute(ctx.db())
            .await?;
        changed(ctx, &meeting.id);
        Ok(note)
    }
}

/// Before a note is deleted: its meeting has none then.
pub(crate) async fn without_note(ctx: &mut Ctx, note: &Id) -> Result<()> {
    let meeting: Option<String> =
        sqlx::query_scalar("UPDATE meetings SET note_id = NULL WHERE note_id = $1 RETURNING id")
            .bind(note.as_str())
            .fetch_optional(ctx.db())
            .await?;
    if let Some(meeting) = meeting {
        changed(ctx, &crate::stored_id(meeting)?);
    }
    Ok(())
}

/// Lets everyone who is in the call now come back later, whatever changes about
/// who may join.
async fn keep_present(ctx: &mut Ctx, meeting: &Row, call: &Id) -> Result<()> {
    let (now, until) = (ctx.now, super::door::admitted_until(meeting, ctx.now));
    for (user, guest) in calls::people_in(ctx.db(), call).await? {
        if guest {
            continue;
        }
        sqlx::query(
            "INSERT INTO meeting_waiting (meeting_id, user_id, kind, state, requested_at,
                expires_at) VALUES ($1, $2, 'early', 'admitted', $3, $4)
             ON CONFLICT (meeting_id, user_id) DO UPDATE SET state = 'admitted', expires_at = $4",
        )
        .bind(meeting.id.as_str())
        .bind(user.as_str())
        .bind(now)
        .bind(until)
        .execute(ctx.db())
        .await?;
    }
    Ok(())
}

/// The meeting's call, if it is still live.
pub(super) async fn live_call(db: &mut PgConnection, meeting: &Row) -> Result<Option<Id>> {
    let Some(call) = &meeting.call else {
        return Ok(None);
    };
    Ok(calls::live_call(db, call).await?.map(|call| call.id))
}

impl Handle for UpdateMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let mut meeting = host(ctx, &self.meeting).await?;
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        if !meeting.is_live() {
            return Err(Error::conflict("This meeting is over."));
        }
        let before = meeting.clone();
        let mut fields = Vec::new();
        // Only what really changes is checked, so that a meeting that has started
        // can still get another title.
        if let Some(starts_at) = self.starts_at.filter(|at| *at != meeting.starts_at) {
            let seen = self.before_starts_at.as_ref();
            check_seen(seen, &meeting.starts_at, &starts_at)?;
            check_start(starts_at, now)?;
            meeting.starts_at = starts_at;
            fields.push("startsAt");
        }
        if self.duration_minutes.is_some() && self.duration_minutes != meeting.duration_minutes {
            check_duration(self.duration_minutes)?;
            let now = meeting.duration_minutes.unwrap_or_default();
            let wanted = self.duration_minutes.unwrap_or_default();
            check_seen(self.before_duration_minutes.as_ref(), &now, &wanted)?;
            meeting.duration_minutes = self.duration_minutes;
            fields.push("durationMinutes");
        }
        if let Some(lead) = self.lead_minutes {
            let lead = lead.clamp(0, MAX_LEAD);
            let seen = self.before_lead_minutes.as_ref();
            check_seen(seen, &meeting.lead_minutes, &lead)?;
            meeting.lead_minutes = lead;
            fields.push("leadMinutes");
        }
        if let Some(name) = &self.title {
            let name = title(name)?;
            let now = store::open(&state, &meeting.id, &meeting.title);
            check_text(self.before_title.as_deref(), &now, &name)?;
            meeting.title = store::seal(&state, &meeting.id, &name)?;
            fields.push("title");
        }
        if let Some(description) = &self.description {
            let description = text(description, "The description", MAX_DESCRIPTION)?;
            let now = meeting.description.as_deref();
            let now = now.map(|sealed| store::open(&state, &meeting.id, sealed));
            let now = now.unwrap_or_default();
            check_text(self.before_description.as_deref(), &now, &description)?;
            meeting.description = match description.is_empty() {
                true => None,
                false => Some(store::seal(&state, &meeting.id, &description)?),
            };
            fields.push("description");
        }
        let listed = store::invited_to(ctx.db(), &meeting.id).await?;
        let mut invited = listed.clone();
        if meeting.channel.is_some() {
            meeting.invite_only = self.invite_only.unwrap_or(meeting.invite_only);
        }
        // A whole list takes the place of the other. An old one would invite somebody again.
        for (wanted, seen, now) in [
            (&self.people, &self.before_people, &listed.people),
            (&self.roles, &self.before_roles, &listed.roles),
        ] {
            if let Some(wanted) = wanted {
                check_list(seen.as_deref(), now, wanted)?;
            }
        }
        if meeting.invite_only {
            invited = list(
                self.people.unwrap_or(invited.people),
                self.roles.unwrap_or(invited.roles),
            );
            if meeting.channel.is_none() && invited == Invited::default() {
                return Err(Error::invalid("Invite at least one person or role."));
            }
        } else {
            invited = Invited::default();
        }
        let guests_changed = invited != listed || meeting.invite_only != before.invite_only;
        let call = live_call(ctx.db(), &meeting).await?;
        if guests_changed {
            if invited != listed {
                check_invited(ctx.db(), &invited).await?;
            }
            if let Some(call) = &call {
                keep_present(ctx, &meeting, call).await?;
            }
            put_invited(ctx.db(), &meeting.id, &invited).await?;
            fields.push("invited");
        }
        if fields.is_empty() {
            return Ok(());
        }
        // A meeting with a live call stays open, whatever its new time. Without
        // one, it opens again when it is due.
        if meeting.status == MeetingStatus::Open && call.is_none() && meeting.opens_at() > now {
            meeting.status = MeetingStatus::Scheduled;
            meeting.call = None;
        }
        sqlx::query(
            "UPDATE meetings SET title = $2, description = $3, starts_at = $4,
                duration_minutes = $5, lead_minutes = $6, invite_only = $7, status = $8,
                call_id = $9, updated_at = $10 WHERE id = $1",
        )
        .bind(meeting.id.as_str())
        .bind(&meeting.title)
        .bind(&meeting.description)
        .bind(meeting.starts_at)
        .bind(meeting.duration_minutes)
        .bind(meeting.lead_minutes)
        .bind(meeting.invite_only)
        .bind(store::status_name(meeting.status))
        .bind(meeting.call.as_ref().map(Id::as_str))
        .bind(now)
        .execute(ctx.db())
        .await?;
        let times = |one: &Row| (one.starts_at, one.opens_at(), one.ends_at());
        if times(&meeting) != times(&before) {
            super::door::move_times(ctx, &meeting).await?;
        }
        turn::plan(ctx, &meeting).await?;
        if let Some(call) = &call {
            // The new time can begin or end the wait of someone alone.
            calls::settle_call(ctx, call).await?;
        }
        changed(ctx, &meeting.id);
        if guests_changed && let Some(call) = &call {
            guests::put_out_with(ctx, None, Some(call)).await?;
            guests::tell_again(ctx, None, Some(call)).await?;
        }
        let moved = (meeting.starts_at, meeting.ends_at(), meeting.lead_minutes)
            != (before.starts_at, before.ends_at(), before.lead_minutes);
        if moved || guests_changed {
            let people = concerned(ctx.db(), &meeting, Some(&user)).await?;
            watch::tell(ctx, &meeting, MeetingMoment::Changed { people }).await?;
        }
        refresh_copies(ctx, &meeting).await?;
        let about = json!({"changed": fields});
        access::audit(ctx, "scheduledCall.update", Some(&meeting.id), about).await
    }
}

impl Handle for LockMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let meeting = host(ctx, &self.meeting).await?;
        if !meeting.is_live() {
            return Err(Error::conflict("This meeting is over."));
        }
        if meeting.locked == self.locked {
            return Ok(());
        }
        if self.locked
            && let Some(call) = live_call(ctx.db(), &meeting).await?
        {
            keep_present(ctx, &meeting, &call).await?;
        }
        sqlx::query("UPDATE meetings SET locked = $2 WHERE id = $1")
            .bind(meeting.id.as_str())
            .bind(self.locked)
            .execute(ctx.db())
            .await?;
        changed(ctx, &meeting.id);
        let about = json!({"locked": self.locked});
        access::audit(ctx, "scheduledCall.lock", Some(&meeting.id), about).await
    }
}

impl Handle for CancelMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let meeting = host(ctx, &self.meeting).await?;
        if !meeting.is_live() {
            return Ok(());
        }
        let user = ctx.user()?;
        // Before the lists are gone.
        let people = concerned(ctx.db(), &meeting, Some(&user)).await?;
        turn::close(ctx, &meeting, MeetingStatus::Cancelled).await?;
        sqlx::query("DELETE FROM meeting_copies WHERE meeting_id = $1")
            .bind(meeting.id.as_str())
            .execute(ctx.db())
            .await?;
        watch::take_copy(ctx, &meeting.id, None).await?;
        watch::tell(ctx, &meeting, MeetingMoment::Cancelled { people }).await?;
        access::audit(ctx, "scheduledCall.cancel", Some(&meeting.id), json!({})).await
    }
}

fn copy_of(state: &State, meeting: &Row, zone: &str) -> MeetingCopy {
    let description = meeting.description.as_deref();
    MeetingCopy {
        meeting: meeting.id.clone(),
        title: store::open(state, &meeting.id, &meeting.title),
        description: description
            .map(|text| store::open(state, &meeting.id, text))
            .unwrap_or_default(),
        url: format!("{}/?meeting={}", state.settings().origin, meeting.id),
        starts_at: meeting.starts_at,
        ends_at: meeting.ends_at(),
        zone: zone.into(),
    }
}

impl Handle for CopyMeeting {
    async fn run(self, ctx: &mut Ctx) -> Result<bool> {
        access::require_addon(ctx.db(), Addon::ScheduledCalls).await?;
        let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
        let viewer = store::viewer(ctx.db(), &user, now).await?;
        let meeting = store::lock(ctx.db(), &self.meeting).await?;
        let meeting = meeting.ok_or_else(Error::not_found)?;
        let Some(zone) = self.zone else {
            sqlx::query("DELETE FROM meeting_copies WHERE meeting_id = $1 AND user_id = $2")
                .bind(meeting.id.as_str())
                .bind(user.as_str())
                .execute(ctx.db())
                .await?;
            watch::take_copy(ctx, &meeting.id, Some(&user)).await?;
            changed(ctx, &meeting.id);
            return Ok(false);
        };
        store::sees(&state, ctx.db(), &viewer, &meeting, now).await?;
        if !meeting.is_live() {
            return Err(Error::conflict("This meeting is over."));
        }
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"/_+-".contains(&b);
        if zone.is_empty() || zone.len() > 64 || !zone.bytes().all(plain) {
            return Err(Error::invalid("That isn't the name of a time zone."));
        }
        sqlx::query(
            "INSERT INTO meeting_copies (meeting_id, user_id, zone) VALUES ($1, $2, $3)
             ON CONFLICT (meeting_id, user_id) DO UPDATE SET zone = $3",
        )
        .bind(meeting.id.as_str())
        .bind(user.as_str())
        .bind(&zone)
        .execute(ctx.db())
        .await?;
        let kept = watch::put_copy(ctx, &user, &copy_of(&state, &meeting, &zone)).await?;
        if !kept {
            copies_ended(ctx, &user, Some(&meeting.id)).await?;
        }
        changed(ctx, &meeting.id);
        Ok(kept)
    }
}

/// This person's copies are gone, or the one of this meeting: they deleted it in
/// their calendar, or disconnected that. Nothing brings it back but a new wish.
///
/// Whoever keeps copies calls this before they touch their own rows.
pub(crate) async fn copies_ended(ctx: &mut Ctx, user: &Id, meeting: Option<&Id>) -> Result<()> {
    let ended: Vec<String> = sqlx::query_scalar(
        "DELETE FROM meeting_copies WHERE user_id = $1 AND ($2::text IS NULL OR meeting_id = $2)
         RETURNING meeting_id",
    )
    .bind(user.as_str())
    .bind(meeting.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for meeting in ended {
        changed(ctx, &crate::stored_id(meeting)?);
    }
    Ok(())
}

/// Brings everyone's copy up to date, and takes it from those who can't see the
/// meeting any more.
pub(super) async fn refresh_copies(ctx: &mut Ctx, meeting: &Row) -> Result<()> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let copies: Vec<(String, String)> = sqlx::query_as(
        "SELECT user_id, zone FROM meeting_copies WHERE meeting_id = $1 ORDER BY user_id
         FOR UPDATE",
    )
    .bind(meeting.id.as_str())
    .fetch_all(ctx.db())
    .await?;
    for (user, zone) in copies {
        let user = crate::stored_id(user)?;
        let seen = match store::viewer(ctx.db(), &user, now).await {
            Ok(viewer) => store::sees(&state, ctx.db(), &viewer, meeting, now).await,
            Err(e) => Err(e),
        };
        match seen {
            Ok(_) => {
                if !watch::put_copy(ctx, &user, &copy_of(&state, meeting, &zone)).await? {
                    // There is no calendar for it any more.
                    copies_ended(ctx, &user, Some(&meeting.id)).await?;
                }
            }
            Err(Error::Failure(_)) => {
                sqlx::query("DELETE FROM meeting_copies WHERE meeting_id = $1 AND user_id = $2")
                    .bind(meeting.id.as_str())
                    .bind(user.as_str())
                    .execute(ctx.db())
                    .await?;
                watch::take_copy(ctx, &meeting.id, Some(&user)).await?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
