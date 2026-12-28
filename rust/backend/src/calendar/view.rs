//! What the person sees: their calendars, and every time that something
//! happens in a range.
use super::{
    CALENDAR, repeat,
    sync::{Details, opened, role},
    wire::Stored,
};
use crate::{Answer, Error, Result, State, View, access, connections::open, stored_id};
use aulora_api::{
    Id,
    access::Addon,
    calendar::{Calendar, Calendars, Event, EventList, Events, MAX_RANGE_MS, Role, When},
};
use std::collections::HashMap;

/// More than fits any screen.
const MAX_EVENTS: usize = 2000;

type CalendarRow = (String, String, String, String, bool, bool, Option<i64>);

impl Answer for Calendars {
    async fn run(self, view: &mut View) -> Result<Vec<Calendar>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        access::require_addon(view.db(), Addon::Calendar).await?;
        let rows: Vec<CalendarRow> = sqlx::query_as(
            "SELECT c.id, c.details, c.time_zone, c.role, c.is_primary, c.selected, c.synced_at
             FROM calendars c JOIN connections n ON n.id = c.connection_id
             WHERE n.user_id = $1 AND n.tokens IS NOT NULL ORDER BY c.is_primary DESC, c.id",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        rows.into_iter()
            .map(
                |(id, details, time_zone, name, primary, selected, synced_at)| {
                    let details: Details = open(&state, CALENDAR, &id, &details)?;
                    Ok(Calendar {
                        id: stored_id(id)?,
                        name: details.name,
                        color: details.color,
                        time_zone,
                        primary,
                        role: role(&name),
                        selected,
                        synced_at,
                    })
                },
            )
            .collect()
    }
}

/// Whether Google lets this person change it, and Aulora can. Series come later.
pub(super) fn editable(role: Role, stored: &Stored, series: Option<&str>) -> bool {
    matches!(role, Role::Owner | Role::Writer)
        && (stored.own || stored.guests_can_modify)
        && stored.ordinary
        && !stored.locked
        && stored.recurrence.is_empty()
        && series.is_none()
}

struct Shown {
    id: Id,
    zone: String,
    role: Role,
}

type EventRow = (String, String, Option<String>, String, String, i64);

impl Shown {
    fn event(&self, row: &EventRow, stored: Stored, incomplete: bool) -> Event {
        let (_, id, series, version, _, _) = row;
        Event {
            calendar: self.id.clone(),
            event: id.clone(),
            editable: editable(self.role, &stored, series.as_deref()),
            series: series
                .clone()
                .or_else(|| (!stored.recurrence.is_empty()).then(|| id.clone())),
            title: stored.title,
            description: stored.description,
            location: stored.location,
            start: stored.start,
            end: stored.end,
            tentative: stored.tentative,
            url: stored.url,
            guests: stored.guests,
            version: version.clone(),
            meeting: stored.meeting,
            incomplete,
        }
    }
}

/// The times of one series in the range, without those that were changed.
fn series(
    state: &State,
    shown: &Shown,
    row: &EventRow,
    changed: &[i64],
    range: (i64, i64),
) -> Result<Vec<(i64, Event)>> {
    let (calendar, id, _, _, details, _) = row;
    let stored = opened(state, calendar, id, details)?;
    let found = repeat::times(
        &stored.start,
        &stored.end,
        &stored.recurrence,
        &shown.zone,
        range,
        MAX_EVENTS + 1,
    );
    let sample = shown.event(row, stored, found.unknown);
    Ok(found
        .times
        .into_iter()
        .filter(|time| !changed.contains(&time.starts_at))
        .map(|time| {
            let event = Event {
                start: time.start,
                end: time.end,
                ..sample.clone()
            };
            (time.starts_at, event)
        })
        .collect())
}

impl Answer for Events {
    async fn run(self, view: &mut View) -> Result<EventList> {
        let length = self.to.checked_sub(self.from);
        if !length.is_some_and(|length| (1..=MAX_RANGE_MS).contains(&length)) {
            return Err(Error::invalid("Ask for a range of up to 62 days."));
        }
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        access::require_addon(view.db(), Addon::Calendar).await?;
        let rows: Vec<(String, String, String, Option<i64>)> = sqlx::query_as(
            "SELECT c.id, c.time_zone, c.role, c.since FROM calendars c
             JOIN connections n ON n.id = c.connection_id
             WHERE n.user_id = $1 AND n.tokens IS NOT NULL AND c.selected",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        let since = rows.iter().filter_map(|row| row.3).max();
        let ids: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
        let mut calendars = HashMap::new();
        for (id, zone, name, _) in rows {
            let shown = Shown {
                id: stored_id(id.clone())?,
                zone,
                role: role(&name),
            };
            calendars.insert(id, shown);
        }
        const LIMIT: i64 = MAX_EVENTS as i64 + 1;
        let single: Vec<EventRow> = sqlx::query_as(
            "SELECT calendar_id, external_id, series_id, version, details, starts_at
             FROM calendar_events
             WHERE calendar_id = ANY($1) AND NOT recurring AND NOT cancelled
                AND starts_at < $3 AND (ends_at > $2 OR starts_at >= $2)
             ORDER BY starts_at, external_id LIMIT $4",
        )
        .bind(&ids)
        .bind(self.from)
        .bind(self.to)
        .bind(LIMIT)
        .fetch_all(view.db())
        .await?;
        let recurring: Vec<EventRow> = sqlx::query_as(
            "SELECT calendar_id, external_id, series_id, version, details, starts_at
             FROM calendar_events
             WHERE calendar_id = ANY($1) AND recurring AND NOT cancelled AND starts_at < $2
             ORDER BY starts_at DESC, external_id LIMIT $3",
        )
        .bind(&ids)
        .bind(self.to)
        .bind(LIMIT)
        .fetch_all(view.db())
        .await?;
        let mut more = single.len() > MAX_EVENTS || recurring.len() > MAX_EVENTS;
        let changes: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT calendar_id, series_id, original_at FROM calendar_events
             WHERE calendar_id = ANY($1) AND series_id IS NOT NULL AND original_at IS NOT NULL",
        )
        .bind(&ids)
        .fetch_all(view.db())
        .await?;
        let mut changed: HashMap<(String, String), Vec<i64>> = HashMap::new();
        for (calendar, series, at) in changes {
            changed.entry((calendar, series)).or_default().push(at);
        }
        let mut events = Vec::new();
        for row in &single {
            let Some(shown) = calendars.get(&row.0) else {
                continue;
            };
            let stored = opened(&state, &row.0, &row.1, &row.4)?;
            events.push((row.5, shown.event(row, stored, false)));
        }
        for row in &recurring {
            let Some(shown) = calendars.get(&row.0) else {
                continue;
            };
            let key = (row.0.clone(), row.1.clone());
            let changed = changed.get(&key).map(Vec::as_slice).unwrap_or_default();
            let range = (self.from, self.to);
            events.extend(series(&state, shown, row, changed, range)?);
        }
        // Whole days first, then by time.
        events.sort_by(|(a, one), (b, other)| {
            let timed = |event: &Event| matches!(event.start, When::Time { .. });
            (a, timed(one), &one.event).cmp(&(b, timed(other), &other.event))
        });
        more |= events.len() > MAX_EVENTS;
        events.truncate(MAX_EVENTS);
        Ok(EventList {
            events: events.into_iter().map(|(_, event)| event).collect(),
            more,
            since,
        })
    }
}
