//! Meetings as they are stored, and who may do what with them.
//!
//! **Locks.** Policy first, then a meeting, then its call. Whoever holds a call's
//! row only reads meetings, so [`gate`](super::gate) never waits for one.
use crate::{
    Error, Result, State,
    access::{self, Permission, Permissions, Scope},
    calls, stored_id,
};
use aulora_api::{
    Id,
    access::{Addon, EVERYONE},
    meetings::{DEFAULT_DURATION, Meeting, MeetingStatus},
};
use aulora_crypto::{Context, scope};
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};
use std::collections::{HashMap, HashSet};

const MINUTE_MS: i64 = 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub id: Id,
    /// Sealed, like the description.
    pub title: String,
    pub description: Option<String>,
    pub starts_at: i64,
    pub duration_minutes: Option<i64>,
    pub lead_minutes: i64,
    pub channel: Option<Id>,
    pub invite_only: bool,
    pub locked: bool,
    pub created_by: Id,
    pub status: MeetingStatus,
    /// Its newest call, which may have ended.
    pub call: Option<Id>,
    pub note: Option<Id>,
}

const ROW: &str = "SELECT m.id, m.title, m.description, m.starts_at, m.duration_minutes,
    m.lead_minutes, m.channel_id, m.invite_only, m.locked, m.created_by, m.status, m.call_id,
    m.note_id
    FROM meetings m";

pub(super) fn status_name(status: MeetingStatus) -> &'static str {
    match status {
        MeetingStatus::Scheduled => "scheduled",
        MeetingStatus::Open => "open",
        MeetingStatus::Ended => "ended",
        MeetingStatus::Cancelled => "cancelled",
    }
}

fn row(raw: PgRow) -> Result<Row> {
    let maybe = |column: &str| -> Result<Option<Id>> {
        let value: Option<String> = raw.try_get(column)?;
        value.map(stored_id).transpose()
    };
    Ok(Row {
        id: stored_id(raw.try_get("id")?)?,
        title: raw.try_get("title")?,
        description: raw.try_get("description")?,
        starts_at: raw.try_get("starts_at")?,
        duration_minutes: raw.try_get("duration_minutes")?,
        lead_minutes: raw.try_get("lead_minutes")?,
        channel: maybe("channel_id")?,
        invite_only: raw.try_get("invite_only")?,
        locked: raw.try_get("locked")?,
        created_by: stored_id(raw.try_get("created_by")?)?,
        status: match raw.try_get::<&str, _>("status")? {
            "scheduled" => MeetingStatus::Scheduled,
            "open" => MeetingStatus::Open,
            "ended" => MeetingStatus::Ended,
            "cancelled" => MeetingStatus::Cancelled,
            _ => return Err(anyhow::anyhow!("a stored state of a meeting is unknown").into()),
        },
        call: maybe("call_id")?,
        note: maybe("note_id")?,
    })
}

impl Row {
    pub fn opens_at(&self) -> i64 {
        self.starts_at - self.lead_minutes * MINUTE_MS
    }
    pub fn ends_at(&self) -> i64 {
        self.starts_at + self.duration_minutes.unwrap_or(DEFAULT_DURATION) * MINUTE_MS
    }
    /// Still to come, or running.
    pub fn is_live(&self) -> bool {
        matches!(self.status, MeetingStatus::Scheduled | MeetingStatus::Open)
    }
    /// Neither over nor cancelled. A host may be in it before it opens.
    pub fn runs(&self, now: i64) -> bool {
        self.is_live() && now < self.ends_at()
    }
    pub fn is_open(&self, now: i64) -> bool {
        self.status == MeetingStatus::Open || (self.is_live() && now >= self.opens_at())
    }
    pub fn info(&self) -> super::MeetingInfo {
        super::MeetingInfo {
            id: self.id.clone(),
            channel: self.channel.clone(),
            created_by: self.created_by.clone(),
            starts_at: self.starts_at,
            opens_at: self.opens_at(),
            ends_at: self.ends_at(),
        }
    }
}

fn context(meeting: &Id) -> Context {
    Context::new(scope::SCHEDULED_CALL).record(meeting.as_str())
}

pub(super) fn seal(state: &State, meeting: &Id, text: &str) -> Result<String> {
    let sealed = state.keys().seal_string(&context(meeting), text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// What a meeting says. One that can't be opened must not hide the others.
pub(super) fn open(state: &State, meeting: &Id, sealed: &str) -> String {
    match state.keys().open_string(&context(meeting), sealed) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("a stored meeting can't be opened: {e}");
            String::new()
        }
    }
}

pub(super) async fn find(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    let found = sqlx::query(AssertSqlSafe(format!("{ROW} WHERE m.id = $1")))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?;
    found.map(row).transpose()
}

pub(super) async fn lock(db: &mut PgConnection, id: &Id) -> Result<Option<Row>> {
    let found = sqlx::query(AssertSqlSafe(format!("{ROW} WHERE m.id = $1 FOR UPDATE")))
        .bind(id.as_str())
        .fetch_optional(db)
        .await?;
    found.map(row).transpose()
}

/// The meeting whose call this is.
pub(super) async fn of_call(db: &mut PgConnection, call: &Id) -> Result<Option<Row>> {
    let found = sqlx::query(AssertSqlSafe(format!("{ROW} WHERE m.call_id = $1")))
        .bind(call.as_str())
        .fetch_optional(db)
        .await?;
    found.map(row).transpose()
}

pub(super) async fn named(db: &mut PgConnection, ids: &[Id]) -> Result<Vec<Row>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let rows = sqlx::query(AssertSqlSafe(format!("{ROW} WHERE m.id = ANY($1)")))
        .bind(ids)
        .fetch_all(db)
        .await?;
    rows.into_iter().map(row).collect()
}

/// Everything that is still to come or running, the next first.
pub(super) async fn live(db: &mut PgConnection) -> Result<Vec<Row>> {
    let sql = format!("{ROW} WHERE m.status IN ('scheduled', 'open') ORDER BY m.starts_at, m.id");
    let rows = sqlx::query(AssertSqlSafe(sql)).fetch_all(db).await?;
    rows.into_iter().map(row).collect()
}

/// Newest start first. `before` continues after a row.
pub(super) async fn between(
    db: &mut PgConnection,
    from: i64,
    until: i64,
    before: Option<(i64, &str)>,
    limit: i64,
) -> Result<Vec<Row>> {
    let sql = format!(
        "{ROW} WHERE m.starts_at BETWEEN $1 AND $2
         AND ($3::bigint IS NULL OR (m.starts_at, m.id) < ($3, $4))
         ORDER BY m.starts_at DESC, m.id DESC LIMIT $5"
    );
    let rows = sqlx::query(AssertSqlSafe(sql))
        .bind(from)
        .bind(until)
        .bind(before.map(|(at, _)| at))
        .bind(before.map(|(_, id)| id))
        .bind(limit)
        .fetch_all(db)
        .await?;
    rows.into_iter().map(row).collect()
}

/// Who is on the list of a meeting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Invited {
    pub people: Vec<Id>,
    pub roles: Vec<Id>,
}

pub(super) async fn invited(
    db: &mut PgConnection,
    meetings: &[&Id],
) -> Result<HashMap<Id, Invited>> {
    let ids: Vec<&str> = meetings.iter().map(|id| id.as_str()).collect();
    let mut found: HashMap<Id, Invited> = HashMap::new();
    let rows = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT meeting_id, user_id, true FROM meeting_people WHERE meeting_id = ANY($1)
         UNION ALL SELECT meeting_id, role_id, false FROM meeting_roles WHERE meeting_id = ANY($1)
         ORDER BY 1, 2",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    for (meeting, id, person) in rows {
        let invited = found.entry(stored_id(meeting)?).or_default();
        let list = match person {
            true => &mut invited.people,
            false => &mut invited.roles,
        };
        list.push(stored_id(id)?);
    }
    Ok(found)
}

pub(super) async fn invited_to(db: &mut PgConnection, meeting: &Id) -> Result<Invited> {
    let mut found = invited(db, &[meeting]).await?;
    Ok(found.remove(meeting).unwrap_or_default())
}

/// A member, with what decides about meetings everywhere.
#[derive(Clone, Debug)]
pub(super) struct Viewer {
    pub user: Id,
    /// In the workspace, without any override.
    permissions: Permissions,
    roles: HashSet<Id>,
}

/// An error for whoever isn't a member.
pub(super) async fn viewer(db: &mut PgConnection, user: &Id, now: i64) -> Result<Viewer> {
    let rights = access::effective(db, user, &Scope::Workspace, now).await?;
    if !rights.member || rights.banned {
        return Err(Error::not_found());
    }
    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT role_id FROM member_roles WHERE user_id = $1
         UNION SELECT $2 FROM members WHERE user_id = $1 AND bot_grants IS NULL",
    )
    .bind(user.as_str())
    .bind(EVERYONE)
    .fetch_all(db)
    .await?;
    Ok(Viewer {
        user: user.clone(),
        permissions: rights.permissions,
        roles: roles.into_iter().map(stored_id).collect::<Result<_>>()?,
    })
}

impl Viewer {
    pub fn has(&self, permission: Permission) -> bool {
        self.permissions.has(permission)
    }
    /// Owners hold every permission, and so this one too.
    pub fn is_administrator(&self) -> bool {
        self.permissions.contains(Permission::Administrator)
    }
    /// Planned it, or is named in it.
    pub fn is_listed(&self, meeting: &Row, invited: &Invited) -> bool {
        meeting.created_by == self.user
            || invited.people.contains(&self.user)
            || invited.roles.iter().any(|role| self.roles.contains(role))
    }
    /// Having planned it isn't enough without the permission to plan.
    pub fn hosts(&self, meeting: &Row) -> bool {
        self.has(Permission::ManageScheduledCalls)
            || (meeting.created_by == self.user && self.has(Permission::ScheduleCalls))
    }
}

/// How someone stands to one meeting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Standing {
    pub administrator: bool,
    /// A host has let them in.
    pub admitted: bool,
    /// Belongs there, also while the door is closed.
    pub named: bool,
    /// May join without asking, whatever the time is.
    pub allowed: bool,
}

impl Standing {
    pub fn early(self) -> bool {
        self.administrator || self.admitted
    }
}

pub(super) async fn standing(
    db: &mut PgConnection,
    viewer: &Viewer,
    meeting: &Row,
    now: i64,
) -> Result<Standing> {
    let admitted: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM meeting_waiting WHERE meeting_id = $1 AND user_id = $2
            AND state = 'admitted' AND expires_at > $3)",
    )
    .bind(meeting.id.as_str())
    .bind(viewer.user.as_str())
    .bind(now)
    .fetch_one(&mut *db)
    .await?;
    let administrator = viewer.is_administrator();
    let named = admitted
        || administrator
        || !meeting.invite_only
        || viewer.is_listed(meeting, &invited_to(db, &meeting.id).await?);
    let passes = !meeting.locked || administrator || viewer.hosts(meeting);
    Ok(Standing {
        administrator,
        admitted,
        named,
        allowed: admitted || (named && passes),
    })
}

/// Whether this person may be in a call of this channel, or without one in a room of its own, and
/// no moderator has put them out of `call`. For a meeting ask [`is_invited`] too.
pub(super) async fn connects(
    db: &mut PgConnection,
    user: &Id,
    channel: Option<&Id>,
    call: Option<&Id>,
    now: i64,
) -> Result<bool> {
    let scope = channel.map_or(Scope::Workspace, |channel| Scope::Channel(channel.clone()));
    match access::allowed(&mut *db, user, Permission::Connect, &scope, now).await {
        Ok(_) => {}
        Err(Error::Failure(_)) => return Ok(false),
        Err(e) => return Err(e),
    }
    Ok(match call {
        Some(call) => !calls::is_removed(db, call, user).await?,
        None => true,
    })
}

/// Whether this person belongs in a meeting. A door that is closed or not open yet changes
/// nothing about that.
pub(super) async fn is_invited(
    db: &mut PgConnection,
    user: &Id,
    meeting: &Row,
    now: i64,
) -> Result<bool> {
    let viewer = match viewer(&mut *db, user, now).await {
        Ok(viewer) => viewer,
        Err(Error::Failure(_)) => return Ok(false),
        Err(e) => return Err(e),
    };
    // Hosts write the list.
    Ok(viewer.hosts(meeting) || standing(db, &viewer, meeting, now).await?.named)
}

/// Whether this person may join a meeting, now or once its door is open.
pub(super) async fn may_join(
    db: &mut PgConnection,
    user: &Id,
    meeting: &Row,
    now: i64,
) -> Result<bool> {
    let (channel, call) = (meeting.channel.as_ref(), meeting.call.as_ref());
    Ok(connects(&mut *db, user, channel, call, now).await?
        && is_invited(db, user, meeting, now).await?)
}

/// Turns rows into what this viewer sees, and leaves out what they may not know
/// about. Keeps the order.
pub(super) async fn show(
    state: &State,
    db: &mut PgConnection,
    viewer: &Viewer,
    rows: Vec<Row>,
    now: i64,
) -> Result<Vec<Meeting>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&Id> = rows.iter().map(|row| &row.id).collect();
    let names: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
    let mut lists = invited(db, &ids).await?;
    let calls: Vec<Id> = rows.iter().filter_map(|row| row.call.clone()).collect();
    let live = calls::live_among(db, &calls).await?;
    let notes = viewer.has(Permission::ViewNotes)
        && access::settings(db).await?.addons.contains(&Addon::Notes);
    let channels: HashMap<Id, Permissions> = access::visible_channels(db, &viewer.user, now)
        .await?
        .into_iter()
        .collect();
    let mine = sqlx::query_as::<_, (String, bool)>(
        "SELECT meeting_id, false FROM meeting_waiting
         WHERE meeting_id = ANY($1) AND user_id = $2 AND state = 'admitted' AND expires_at > $3
         UNION ALL SELECT meeting_id, true FROM meeting_copies
         WHERE meeting_id = ANY($1) AND user_id = $2",
    )
    .bind(names)
    .bind(viewer.user.as_str())
    .bind(now)
    .fetch_all(&mut *db)
    .await?;
    let has = |id: &Id, copy: bool| mine.iter().any(|row| row.0 == id.as_str() && row.1 == copy);
    let mut seen = Vec::with_capacity(rows.len());
    for row in rows {
        let invited = lists.remove(&row.id).unwrap_or_default();
        let listed = viewer.is_listed(&row, &invited);
        let view = Permission::ViewScheduledCalls;
        let visible = match &row.channel {
            Some(channel) => channels
                .get(channel)
                .is_some_and(|held| held.has(view) || (row.invite_only && listed)),
            None => listed || (viewer.has(view) && viewer.has(Permission::ManageScheduledCalls)),
        };
        if !visible {
            continue;
        }
        let administrator = viewer.is_administrator();
        let hosts = viewer.hosts(&row);
        let admitted = has(&row.id, false);
        let named = administrator || !row.invite_only || listed;
        seen.push(Meeting {
            title: open(state, &row.id, &row.title),
            description: row
                .description
                .as_deref()
                .map(|text| open(state, &row.id, text))
                .unwrap_or_default(),
            starts_at: row.starts_at,
            duration_minutes: row.duration_minutes,
            lead_minutes: row.lead_minutes,
            opens_at: row.opens_at(),
            ends_at: row.ends_at(),
            invite_only: row.invite_only,
            people: invited.people,
            roles: invited.roles,
            status: row.status,
            locked: row.locked,
            invited: admitted || (named && (!row.locked || administrator || hosts)),
            hosts: hosts && row.is_live(),
            early: (administrator || admitted) && row.is_live(),
            copied: has(&row.id, true),
            note: row.note.filter(|_| notes),
            channel: row.channel,
            created_by: row.created_by,
            call: row.call.filter(|call| live.contains(call)),
            id: row.id,
        });
    }
    Ok(seen)
}

/// One meeting that this viewer can see, and otherwise nothing at all.
pub(super) async fn sees(
    state: &State,
    db: &mut PgConnection,
    viewer: &Viewer,
    meeting: &Row,
    now: i64,
) -> Result<Meeting> {
    let mut seen = show(state, db, viewer, vec![meeting.clone()], now).await?;
    seen.pop().ok_or_else(Error::not_found)
}
