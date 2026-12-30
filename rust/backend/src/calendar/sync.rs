//! Reads calendars and events from Google.
//!
//! A first or new read goes through every page from a year ago on. Its last
//! page has a sync token, and from then on Google sends only what changed. Each
//! page and the place to go on are saved together, so a restart repeats at most
//! one page. If Google forgets the token (410), everything is read again, and
//! the old events stay until the new read is complete. How much of it is stored
//! is in [`keep`].
use super::{
    CALENDAR, EVENT, POLL_MS, PUSHED_MS, busy,
    keep::{self, Window},
    meetings, push,
    wire::{Entry, Found, entry},
};
use crate::{
    Ctx, Job, Request, Result, Run, State, access,
    connections::{
        Access, Answer, GOOGLE_API, Trouble, Whose, call, open, personal, seal, sees_busy,
    },
    new_id, stored_id,
};
use aulora_api::{
    Id,
    access::Addon,
    calendar::{MAX_SELECTED, Role},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use url::form_urlencoded::byte_serialize;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How far back events are read.
pub(super) const PAST_MS: i64 = 365 * DAY_MS;
const LIST_MS: i64 = 60 * 60 * 1000;
/// Google may answer 410 again. Then the next round tries.
const RESTARTS: usize = 2;

pub(super) fn encode(part: &str) -> String {
    // In a path a space is `%20`. The serializer writes `+`.
    byte_serialize(part.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

pub(super) async fn google(
    state: &State,
    connection: &Id,
    needs: Access,
    request: impl Fn() -> Request + Send + Sync,
) -> Result<Answer, Trouble> {
    call(state, Whose::Connection(connection), needs, || {
        let mut request = request().header("accept", "application/json");
        request.max_reply = 16 * 1024 * 1024;
        request.timeout = Duration::from_secs(20);
        request
    })
    .await
}

pub(super) async fn read(state: &State, connection: &Id, path: &str) -> Result<Value, Trouble> {
    let url = format!("{GOOGLE_API}/calendar/v3{path}");
    let answer = google(state, connection, Access::Read, || Request::get(&url)).await?;
    answer.json()
}

/// A calendar's name and color.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Details {
    pub name: String,
    pub color: Option<String>,
}

pub(super) fn role_name(role: Role) -> &'static str {
    match role {
        Role::FreeBusy => "free_busy",
        Role::Reader => "reader",
        Role::Writer => "writer",
        Role::Owner => "owner",
    }
}

pub(super) fn role(name: &str) -> Role {
    match name {
        "owner" => Role::Owner,
        "writer" => Role::Writer,
        "reader" => Role::Reader,
        _ => Role::FreeBusy,
    }
}

/// Reads which calendars there are.
#[derive(Serialize, Deserialize)]
pub(super) struct List {
    pub connection: Id,
}

struct Listed {
    external: String,
    details: Details,
    zone: String,
    role: Role,
    primary: bool,
    shown: bool,
}

fn listed(value: &Value) -> Option<Listed> {
    if value["deleted"] == true {
        return None;
    }
    let text = |name: &str| value[name].as_str().map(str::to_owned);
    let color = text("backgroundColor").filter(|color| {
        color.len() == 7
            && color.starts_with('#')
            && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
    });
    let external = text("id")?;
    let primary = value["primary"] == true;
    Some(Listed {
        details: Details {
            name: text("summaryOverride")
                .or_else(|| text("summary"))
                .unwrap_or_else(|| external.clone()),
            color,
        },
        zone: text("timeZone").unwrap_or_else(|| "UTC".into()),
        role: match value["accessRole"].as_str()? {
            "owner" => Role::Owner,
            "writer" => Role::Writer,
            // Private events are hidden from these, and can't be changed.
            "writerWithoutPrivateAccess" | "reader" => Role::Reader,
            _ => Role::FreeBusy,
        },
        primary,
        shown: primary || value["selected"] == true,
        external,
    })
}

impl Job for List {
    const KIND: &'static str = "calendar.list";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let id = self.connection.as_str();
        // Before Google is asked. Its answer says nothing about what was refused later.
        let refused: Vec<String> = sqlx::query_scalar(
            "SELECT external_id FROM calendars WHERE connection_id = $1
                AND refused_role IS NOT NULL",
        )
        .bind(id)
        .fetch_all(state.pool())
        .await?;
        let refused: HashSet<String> = refused.into_iter().collect();
        let mut found = Vec::new();
        let mut page = String::new();
        loop {
            let path = format!("/users/me/calendarList?maxResults=250{page}");
            let value = match read(state, &self.connection, &path).await {
                Ok(value) => value,
                Err(trouble) => return trouble.for_job(),
            };
            let rows = value["items"].as_array().into_iter().flatten();
            found.extend(rows.filter_map(listed));
            match value["nextPageToken"].as_str() {
                Some(token) => page = format!("&pageToken={}", encode(token)),
                None => break,
            }
        }
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        let owner: Option<(String, Vec<String>)> = sqlx::query_as(
            "SELECT user_id, scopes FROM connections WHERE id = $1 AND tokens IS NOT NULL
             FOR SHARE",
        )
        .bind(id)
        .fetch_optional(ctx.db())
        .await?;
        let Some((owner, scopes)) = owner else {
            return Ok(());
        };
        let sees_busy = sees_busy(&scopes);
        let owner = stored_id(owner)?;
        // New ones are shown as at Google, as long as there is room. The main one comes first.
        let mut selected = super::selected(&mut ctx, &owner).await?;
        let known: Vec<(String, String)> =
            sqlx::query_as("SELECT external_id, role FROM calendars WHERE connection_id = $1")
                .bind(id)
                .fetch_all(ctx.db())
                .await?;
        let known: HashMap<String, String> = known.into_iter().collect();
        found.sort_by_key(|one| !one.primary);
        let names: Vec<String> = found.iter().map(|one| one.external.clone()).collect();
        for one in found {
            let readable = one.role != Role::FreeBusy || sees_busy;
            let before = known.get(&one.external).map(|before| role(before));
            let is_new = before.is_none();
            // Then nothing that was read before is of any use, or may be shown.
            let turns = before.is_some_and(|before| {
                before != one.role && [before, one.role].contains(&Role::FreeBusy)
            });
            let shows = is_new && one.shown && readable && selected < MAX_SELECTED;
            selected += usize::from(shows);
            let calendar = new_id(now);
            // The details are bound to the row's own ID, so they come second.
            // One that was refused with the role that it still has can't be read, and is turned
            // off. With another role it is read again.
            let (calendar, shown, unread) = sqlx::query_as::<_, (String, bool, bool)>(
                "INSERT INTO calendars AS c (id, connection_id, external_id, details, time_zone,
                    role, is_primary, selected, due_at) VALUES ($1, $2, $3, '', $4, $5, $6, $7, $8)
                 ON CONFLICT (connection_id, external_id) DO UPDATE SET role = $5,
                    is_primary = $6, time_zone = $4,
                    selected = c.selected AND $9
                        AND NOT ($10 AND c.refused_role IS NOT DISTINCT FROM $5),
                    refused_role = CASE WHEN $10 THEN NULL ELSE c.refused_role END,
                    sync_token = CASE WHEN c.time_zone = $4 THEN c.sync_token END,
                    page_token = CASE WHEN c.time_zone = $4 THEN c.page_token END,
                    full_run = CASE WHEN c.time_zone = $4 THEN c.full_run END
                 RETURNING id, selected, sync_token IS NULL",
            )
            .bind(calendar.as_str())
            .bind(id)
            .bind(&one.external)
            .bind(&one.zone)
            .bind(role_name(one.role))
            .bind(one.primary)
            .bind(shows)
            .bind(now)
            .bind(readable)
            .bind(refused.contains(&one.external))
            .fetch_one(ctx.db())
            .await?;
            sqlx::query("UPDATE calendars SET details = $2 WHERE id = $1")
                .bind(&calendar)
                .bind(seal(state, CALENDAR, &calendar, &one.details)?)
                .execute(ctx.db())
                .await?;
            if !readable || turns {
                super::clear(&mut ctx, &calendar).await?;
            }
            // Nothing is left of what was known, so it can't wait for its next turn.
            if shown && (unread || turns) {
                ask(&mut ctx, &stored_id(calendar)?, now).await?;
            }
        }
        sqlx::query("DELETE FROM calendars WHERE connection_id = $1 AND NOT external_id = ANY($2)")
            .bind(id)
            .bind(names)
            .execute(ctx.db())
            .await?;
        sqlx::query(
            "UPDATE calendar_lists SET synced_at = $2, due_at = $3 WHERE connection_id = $1",
        )
        .bind(id)
        .bind(now)
        .bind(now + LIST_MS)
        .execute(ctx.db())
        .await?;
        ctx.emit(personal(&owner), "calendar", json!({}));
        ctx.commit().await
    }
}

/// Reads the events of one calendar, as far as they are new.
#[derive(Serialize, Deserialize)]
pub(super) struct Pull {
    pub calendar: Id,
}

/// At most one for each calendar waits, so many notifications cost one read.
pub(super) async fn ask(ctx: &mut Ctx, calendar: &Id, at: i64) -> Result<()> {
    let job = Pull {
        calendar: calendar.clone(),
    };
    ctx.enqueue(&job, Some(calendar.as_str()), at).await
}

type Row = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    String,
);

/// Where the read of a calendar stands.
#[derive(PartialEq, Eq)]
struct Place {
    connection: Id,
    owner: Id,
    external: String,
    zone: String,
    sync_token: Option<String>,
    page_token: Option<String>,
    full_run: Option<String>,
    since: Option<i64>,
    /// If not everything is stored.
    kept: Option<Window>,
    role: Role,
}

const PLACE: &str = "SELECT c.connection_id, n.user_id, c.external_id, c.time_zone, c.sync_token,
        c.page_token, c.full_run, c.since, c.kept_from, c.kept_to, c.role
     FROM calendars c JOIN connections n ON n.id = c.connection_id
     WHERE c.id = $1 AND c.selected AND n.tokens IS NOT NULL";
const PLACE_LOCKED: &str = "SELECT c.connection_id, n.user_id, c.external_id, c.time_zone,
        c.sync_token, c.page_token, c.full_run, c.since, c.kept_from, c.kept_to, c.role
     FROM calendars c JOIN connections n ON n.id = c.connection_id
     WHERE c.id = $1 AND c.selected AND n.tokens IS NOT NULL
     FOR NO KEY UPDATE OF c FOR SHARE OF n";

fn place(row: Row) -> Result<Place> {
    let (
        connection,
        owner,
        external,
        zone,
        sync_token,
        page_token,
        full_run,
        since,
        from,
        to,
        name,
    ) = row;
    Ok(Place {
        connection: stored_id(connection)?,
        owner: stored_id(owner)?,
        external,
        zone,
        sync_token,
        page_token,
        full_run,
        since,
        kept: from.zip(to),
        role: role(&name),
    })
}

impl Pull {
    async fn place(&self, ctx: &mut Ctx) -> Result<Option<Place>> {
        let row: Option<Row> = sqlx::query_as(PLACE_LOCKED)
            .bind(self.calendar.as_str())
            .fetch_optional(ctx.db())
            .await?;
        row.map(place).transpose()
    }

    /// Forgets the token, so that the next read is a full one.
    async fn restart(&self, run: &Run, place: &Place) -> Result<()> {
        let mut ctx = run.begin().await?;
        if self.place(&mut ctx).await?.as_ref() != Some(place) {
            return Ok(());
        }
        let run_id = ctx.new_id();
        let since = ctx.now - PAST_MS;
        sqlx::query(
            "UPDATE calendars SET sync_token = NULL, page_token = NULL, full_run = $2, since = $3,
                kept_from = NULL, kept_to = NULL WHERE id = $1",
        )
        .bind(self.calendar.as_str())
        .bind(run_id.as_str())
        .bind(since)
        .execute(ctx.db())
        .await?;
        ctx.commit().await
    }

    /// Saves a page with the place to go on. Returns whether there is more.
    async fn save(&self, run: &Run, before: &Place, value: &Value) -> Result<bool> {
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        // Another read, a new selection or a disconnect came first.
        if self.place(&mut ctx).await?.as_ref() != Some(before) {
            return Ok(false);
        }
        let id = self.calendar.as_str();
        let rows = value["items"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for row in rows {
            if let Some(entry) = entry(row, &before.zone) {
                store(&mut ctx, id, entry, before.kept).await?;
            }
        }
        if !rows.is_empty() {
            keep::prune(&mut ctx, id, before.full_run.as_deref()).await?;
        }
        if let Some(token) = value["nextPageToken"].as_str() {
            sqlx::query("UPDATE calendars SET page_token = $2 WHERE id = $1")
                .bind(id)
                .bind(token)
                .execute(ctx.db())
                .await?;
            ctx.commit().await?;
            return Ok(true);
        }
        if before.full_run.is_some() {
            sqlx::query(
                "DELETE FROM calendar_events WHERE calendar_id = $1 AND run IS DISTINCT FROM $2",
            )
            .bind(id)
            .bind(&before.full_run)
            .execute(ctx.db())
            .await?;
        }
        // Without a token the next round reads everything again.
        sqlx::query(
            "UPDATE calendars SET sync_token = $2, page_token = NULL, full_run = NULL,
                limited = kept_from IS NOT NULL, synced_at = $3, due_at = $3 + CASE WHEN EXISTS (
                    SELECT 1 FROM calendar_channels h WHERE h.calendar_id = calendars.id
                        AND h.resource_id IS NOT NULL AND h.expires_at > $3)
                    THEN $5::bigint ELSE $4::bigint END,
                refused_role = NULL
             WHERE id = $1",
        )
        .bind(id)
        .bind(value["nextSyncToken"].as_str())
        .bind(now)
        .bind(POLL_MS)
        .bind(PUSHED_MS)
        .execute(ctx.db())
        .await?;
        if !rows.is_empty() || before.page_token.is_some() || before.full_run.is_some() {
            let data = json!({"calendar": self.calendar});
            ctx.emit(personal(&before.owner), "calendar", data);
        }
        ctx.commit().await?;
        Ok(false)
    }
}

impl Job for Pull {
    const KIND: &'static str = "calendar.sync";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let mut restarts = 0;
        loop {
            let row: Option<Row> = sqlx::query_as(PLACE)
                .bind(self.calendar.as_str())
                .fetch_optional(state.pool())
                .await?;
            let Some(place) = row.map(place).transpose()? else {
                return Ok(());
            };
            if place.role == Role::FreeBusy {
                let of = busy::Of {
                    connection: &place.connection,
                    owner: &place.owner,
                    external: &place.external,
                };
                return busy::read(run, &self, of).await;
            }
            let is_new = place.sync_token.is_none();
            let is_due = keep::is_due(place.kept, place.since, state.now());
            if place.full_run.is_none() && (is_new || is_due) {
                self.restart(run, &place).await?;
                continue;
            }
            // Every page repeats the parameters of the first one.
            let mut path = format!(
                "/calendars/{}/events?maxResults=250",
                encode(&place.external)
            );
            if place.full_run.is_some() {
                let since = place.since.unwrap_or_default();
                let since =
                    jiff::Timestamp::from_millisecond(since).map_err(anyhow::Error::from)?;
                path += &format!("&timeMin={}", encode(&since.to_string()));
            } else if let Some(token) = &place.sync_token {
                path += &format!("&syncToken={}", encode(token));
            }
            if let Some(token) = &place.page_token {
                path += &format!("&pageToken={}", encode(token));
            }
            let value = match read(state, &place.connection, &path).await {
                Ok(value) => value,
                // The token has expired. Google may say 400 for that of a page.
                Err(Trouble::Refused(status))
                    if status == 410 || (status == 400 && place.page_token.is_some()) =>
                {
                    restarts += 1;
                    self.restart(run, &place).await?;
                    if restarts > RESTARTS {
                        return Ok(());
                    }
                    continue;
                }
                Err(Trouble::Refused(403 | 404)) => {
                    let Place {
                        connection, owner, ..
                    } = &place;
                    return unshared(run, &self.calendar, connection, owner, place.role).await;
                }
                Err(trouble) => return trouble.for_job(),
            };
            if !self.save(run, &place, &value).await? {
                return push::ensure(run, &self.calendar, &place.connection, &place.external).await;
            }
        }
    }
}

/// Google doesn't say with this role what is in it. Either it isn't shared with this person any
/// more, or in another way. What was read goes at once, and the list says which of both it is.
pub(super) async fn unshared(
    run: &Run,
    calendar: &Id,
    connection: &Id,
    owner: &Id,
    role: Role,
) -> Result<()> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let id = calendar.as_str();
    // The list can have been quicker. Then it has asked again already.
    let is_same: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM calendars WHERE id = $1 AND selected AND role = $2 FOR NO KEY UPDATE",
    )
    .bind(id)
    .bind(role_name(role))
    .fetch_optional(ctx.db())
    .await?;
    if is_same.is_none() {
        return Ok(());
    }
    super::clear(&mut ctx, id).await?;
    sqlx::query("UPDATE calendars SET refused_role = role WHERE id = $1")
        .bind(id)
        .execute(ctx.db())
        .await?;
    let job = List {
        connection: connection.clone(),
    };
    ctx.enqueue(&job, Some(connection.as_str()), now).await?;
    ctx.emit(personal(owner), "calendar", json!({"calendar": calendar}));
    ctx.commit().await
}

/// Where the next read of a calendar goes on: its token, its page, and its full read.
pub(super) type Progress = (Option<String>, Option<String>, Option<String>);

/// Ask it before a change of ours leaves, for [`apply`].
pub(super) async fn progress(state: &State, calendar: &str) -> Result<Option<Progress>> {
    let found =
        sqlx::query_as("SELECT sync_token, page_token, full_run FROM calendars WHERE id = $1")
            .bind(calendar)
            .fetch_optional(state.pool())
            .await?;
    Ok(found)
}

type Standing = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

/// Stores what a change of ours brought, and has the calendar read.
///
/// The answer can have taken long. If a read has gone on since `before`, it can have brought something
/// newer, and no later one brings that again. Then nothing is stored here: that read had it, or the next
/// one does. The same while a read is just going on.
pub(super) async fn apply(
    ctx: &mut Ctx,
    calendar: &str,
    before: Option<&Progress>,
    changes: Vec<Entry>,
) -> Result<()> {
    let now = ctx.now;
    // First, because a read locks its job before the calendar.
    ask(ctx, &stored_id(calendar.to_owned())?, now).await?;
    let found: Option<Standing> = sqlx::query_as(
        "SELECT sync_token, page_token, full_run, kept_from, kept_to FROM calendars
         WHERE id = $1 FOR SHARE SKIP LOCKED",
    )
    .bind(calendar)
    .fetch_optional(ctx.db())
    .await?;
    let Some((sync, page, full, from, to)) = found else {
        return Ok(());
    };
    if before != Some(&(sync, page, full)) {
        return Ok(());
    }
    for change in changes {
        store(ctx, calendar, change, from.zip(to)).await?;
    }
    Ok(())
}

/// Stores one entry, if it is in what is kept. It counts for a full read that goes on, so
/// that the read doesn't remove what a change of ours just brought.
async fn store(ctx: &mut Ctx, calendar: &str, entry: Entry, kept: Option<Window>) -> Result<()> {
    let state = ctx.state.clone();
    let outside = kept.and_then(|window| match &entry {
        Entry::Gone(_) => None,
        Entry::Cancelled {
            id, original_at, ..
        } => (!keep::holds_moment(window, *original_at)).then_some(id),
        Entry::Event(found) => (!keep::holds(window, found)).then_some(&found.id),
    });
    if let Some(id) = outside {
        // It can have been nearer before.
        sqlx::query("DELETE FROM calendar_events WHERE calendar_id = $1 AND external_id = $2")
            .bind(calendar)
            .bind(id)
            .execute(ctx.db())
            .await?;
        return Ok(());
    }
    const SAVE: &str = "INSERT INTO calendar_events (calendar_id, external_id, series_id,
            original_at, starts_at, ends_at, recurring, cancelled, version, details, run)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
            (SELECT full_run FROM calendars WHERE id = $1))
         ON CONFLICT (calendar_id, external_id) DO UPDATE SET series_id = $3, original_at = $4,
            starts_at = $5, ends_at = $6, recurring = $7, cancelled = $8, version = $9,
            details = $10, run = excluded.run";
    match entry {
        Entry::Gone(id) => {
            sqlx::query(
                "DELETE FROM calendar_events
                 WHERE calendar_id = $1 AND (external_id = $2 OR series_id = $2)",
            )
            .bind(calendar)
            .bind(&id)
            .execute(ctx.db())
            .await?;
            meetings::gone(ctx, calendar, &id).await
        }
        Entry::Cancelled {
            id,
            series,
            original_at,
            version,
        } => {
            sqlx::query(SAVE)
                .bind(calendar)
                .bind(id)
                .bind(series)
                .bind(original_at)
                .bind(None::<i64>)
                .bind(None::<i64>)
                .bind(false)
                .bind(true)
                .bind(version)
                .bind("")
                .execute(ctx.db())
                .await?;
            Ok(())
        }
        Entry::Event(found) => {
            let Found {
                id,
                version,
                series,
                original_at,
                starts_at,
                ends_at,
                stored,
            } = *found;
            let details = seal(&state, EVENT, &record(calendar, &id), &stored)?;
            sqlx::query(SAVE)
                .bind(calendar)
                .bind(id)
                .bind(series)
                .bind(original_at)
                .bind(starts_at)
                .bind(ends_at)
                .bind(!stored.recurrence.is_empty())
                .bind(false)
                .bind(version)
                .bind(details)
                .execute(ctx.db())
                .await?;
            Ok(())
        }
    }
}

/// What an event's details are bound to.
fn record(calendar: &str, event: &str) -> String {
    format!("{calendar}/{event}")
}

pub(super) fn opened(
    state: &State,
    calendar: &str,
    event: &str,
    details: &str,
) -> Result<super::wire::Stored> {
    open(state, EVENT, &record(calendar, event), details)
}

/// Finds what is due, and channels that nobody needs any more.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}
impl Job for Sweep {
    const KIND: &'static str = "calendar.sweep";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        // What is due stays due.
        if !access::addon_on(ctx.db(), Addon::Calendar).await? {
            return Ok(());
        }
        let lists: Vec<String> = sqlx::query_scalar(
            "UPDATE calendar_lists SET due_at = $2 WHERE connection_id = ANY(ARRAY(
                SELECT l.connection_id FROM calendar_lists l
                JOIN connections n ON n.id = l.connection_id
                WHERE l.due_at <= $1 AND n.tokens IS NOT NULL
                    AND coalesce(n.resting_until, 0) <= $1
                ORDER BY l.due_at LIMIT 200))
             RETURNING connection_id",
        )
        .bind(now)
        .bind(now + LIST_MS)
        .fetch_all(ctx.db())
        .await?;
        for id in lists {
            let job = List {
                connection: stored_id(id.clone())?,
            };
            ctx.enqueue(&job, Some(&id), now).await?;
        }
        let calendars: Vec<String> = sqlx::query_scalar(
            "UPDATE calendars SET due_at = $2 WHERE id = ANY(ARRAY(
                SELECT c.id FROM calendars c JOIN connections n ON n.id = c.connection_id
                WHERE c.selected AND c.due_at <= $1 AND n.tokens IS NOT NULL
                    AND coalesce(n.resting_until, 0) <= $1
                ORDER BY c.due_at LIMIT 500))
             RETURNING id",
        )
        .bind(now)
        .bind(now + POLL_MS)
        .fetch_all(ctx.db())
        .await?;
        for id in calendars {
            ask(&mut ctx, &stored_id(id)?, now).await?;
        }
        push::sweep(&mut ctx).await?;
        ctx.commit().await
    }
}
