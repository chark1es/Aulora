//! What the person sees: their calendars, and every time that something
//! happens in a range.
use super::{
    CALENDAR, DAY_MS,
    keep::{FAR, Window},
    pick::Earliest,
    repeat::{Series, Work},
    sync::{Details, opened, role},
    wire::Stored,
};
use crate::{Answer, Error, Result, State, View, access, connections::open, stored_id};
use aulora_api::{
    Id,
    access::Addon,
    calendar::{Calendar, Calendars, Event, EventList, Events, MAX_RANGE_MS, Role, When},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

/// More than fits any screen.
const MAX_EVENTS: usize = 2000;
/// For all events of an answer together. Each time of a series says its whole text again.
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// How much of what is stored is read at once to look for times.
const BATCH: usize = 1024 * 1024;
/// How many days one request looks at. 2,000 daily series need fewer than
/// 300,000 for the longest range, however long ago they began.
const MAX_DAYS: u64 = 5_000_000;

type CalendarRow = (
    String,
    String,
    String,
    String,
    bool,
    bool,
    Option<i64>,
    bool,
);

impl Answer for Calendars {
    async fn run(self, view: &mut View) -> Result<Vec<Calendar>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        access::require_addon(view.db(), Addon::Calendar).await?;
        let rows: Vec<CalendarRow> = sqlx::query_as(
            "SELECT c.id, c.details, c.time_zone, c.role, c.is_primary, c.selected, c.synced_at,
                c.limited
             FROM calendars c JOIN connections n ON n.id = c.connection_id
             WHERE n.user_id = $1 AND n.tokens IS NOT NULL ORDER BY c.is_primary DESC, c.id",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        rows.into_iter()
            .map(
                |(id, details, time_zone, name, primary, selected, synced_at, limited)| {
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
                        limited,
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
    /// Outside of this, changed times of a series can be missing, so none of them is shown.
    kept: Option<Window>,
}

/// One event or one series, without what people read of it.
struct Source {
    calendar: String,
    event: String,
    /// About how much each of its times takes in an answer.
    bytes: usize,
    recurring: bool,
}

/// The calendar, the event, its start and the length of what is stored.
type SourceRow = (String, String, i64, i32);

fn source((calendar, event, _, length): SourceRow, recurring: bool) -> Source {
    Source {
        // Names, IDs and times come on top.
        bytes: usize::try_from(length).unwrap_or_default() + 2 * event.len() + 512,
        calendar,
        event,
        recurring,
    }
}

const SINGLE: &str = "SELECT calendar_id, external_id, starts_at, octet_length(details)
        + octet_length(version) + octet_length(coalesce(series_id, ''))
     FROM calendar_events
     WHERE calendar_id = ANY($1) AND NOT recurring AND NOT cancelled
        AND starts_at < $3 AND (ends_at > $2 OR starts_at >= $2)
     ORDER BY starts_at, external_id LIMIT $4";
const RECURRING: &str = "SELECT calendar_id, external_id, starts_at, octet_length(details)
        + octet_length(version)
     FROM calendar_events
     WHERE calendar_id = ANY($1) AND recurring AND NOT cancelled AND starts_at < $2
     ORDER BY starts_at DESC, external_id LIMIT $3";
/// With the times in the range that were changed. They are events of their own.
const RULES: &str = "SELECT w.place, e.calendar_id, e.external_id, e.details,
        ARRAY(SELECT c.original_at FROM calendar_events c
            WHERE c.calendar_id = e.calendar_id AND c.series_id = e.external_id
                AND c.original_at < $4 AND c.original_at > $3 - (e.ends_at - e.starts_at) - $5)
     FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS w (calendar, event, place)
     JOIN calendar_events e ON e.calendar_id = w.calendar AND e.external_id = w.event
     ORDER BY w.place";
const SHOWN: &str = "SELECT w.place, e.series_id, e.version, e.details
     FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS w (calendar, event, place)
     JOIN calendar_events e ON e.calendar_id = w.calendar AND e.external_id = w.event";

/// Its ID, zone and role, from when on it was read, and what is kept.
type ShownCalendar = (
    String,
    String,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);
type RuleRow = (i64, String, String, String, Vec<i64>);
type ShownRow = (i64, Option<String>, String, String);

impl Shown {
    fn event(
        &self,
        id: &str,
        series: Option<String>,
        version: String,
        stored: Stored,
        incomplete: bool,
    ) -> Event {
        Event {
            calendar: self.id.clone(),
            event: id.to_owned(),
            editable: editable(self.role, &stored, series.as_deref()),
            series: series.or_else(|| (!stored.recurrence.is_empty()).then(|| id.to_owned())),
            title: stored.title,
            description: stored.description,
            location: stored.location,
            start: stored.start,
            end: stored.end,
            tentative: stored.tentative,
            url: stored.url,
            guests: stored.guests,
            version,
            meeting: stored.meeting,
            incomplete,
        }
    }
}

/// Which row of a list with places from 1 this is.
fn index(place: i64) -> usize {
    usize::try_from(place - 1).unwrap_or(usize::MAX)
}

/// The calendars and events of these, for `unnest`.
fn names<'a>(sources: impl Iterator<Item = &'a Source>) -> (Vec<String>, Vec<String>) {
    sources
        .map(|one| (one.calendar.clone(), one.event.clone()))
        .unzip()
}

/// Where the next batch ends. It has at least one series.
fn batch(sources: &[Source], from: usize) -> usize {
    let mut bytes = 0;
    let fits = sources[from..].iter().take_while(|one| {
        bytes += one.bytes;
        bytes <= BATCH
    });
    from + fits.count().max(1)
}

/// Looks for the times of a range. Reading what is sealed and following rules takes its time,
/// so this happens away from the other requests.
struct Search {
    state: State,
    calendars: Arc<HashMap<String, Shown>>,
    range: (i64, i64),
    earliest: Earliest,
    days: Work,
    /// Series with a rule that isn't understood.
    unknown: HashSet<usize>,
}

impl Search {
    /// `first` is the number of the first series among all events.
    fn follow(mut self, rows: Vec<RuleRow>, first: usize) -> Result<Self> {
        for (place, calendar, event, details, changed) in rows {
            let Some(shown) = self.calendars.get(&calendar) else {
                continue;
            };
            let stored = opened(&self.state, &calendar, &event, &details)?;
            let number = first + index(place);
            let (from, to) = shown.kept.unwrap_or(self.range);
            let range = (from.max(self.range.0), to.min(self.range.1));
            if range.0 >= range.1 {
                continue;
            }
            let days = &mut self.days;
            let earliest = &mut self.earliest;
            if !earliest.add_series(number, &stored, &shown.zone, &changed, range, days) {
                self.unknown.insert(number);
            }
            if self.days.is_spent() {
                break;
            }
        }
        Ok(self)
    }
}

/// Every time of one event that an answer shows.
fn each_time(sample: Event, zone: &str, starts: &[i64]) -> Vec<(i64, Event)> {
    let Some(series) = Series::new(&sample.start, &sample.end, zone) else {
        return vec![];
    };
    let times = starts.iter().filter_map(|at| {
        let (start, end) = series.time(*at)?;
        let event = Event {
            start,
            end,
            ..sample.clone()
        };
        Some((*at, event))
    });
    times.collect()
}

async fn aside<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(anyhow::Error::from)?
}

impl Answer for Events {
    async fn run(self, view: &mut View) -> Result<EventList> {
        let length = self.to.checked_sub(self.from);
        if !length.is_some_and(|length| (1..=MAX_RANGE_MS).contains(&length)) {
            return Err(Error::invalid("Ask for a range of up to 62 days."));
        }
        let range = (self.from.clamp(-FAR, FAR), self.to.clamp(-FAR, FAR));
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        access::require_addon(view.db(), Addon::Calendar).await?;
        let rows: Vec<ShownCalendar> = sqlx::query_as(
            "SELECT c.id, c.time_zone, c.role, c.since, c.kept_from, c.kept_to FROM calendars c
             JOIN connections n ON n.id = c.connection_id
             WHERE n.user_id = $1 AND n.tokens IS NOT NULL AND c.selected",
        )
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        let since = rows.iter().filter_map(|row| row.3).max();
        let limited = rows.iter().any(|row| {
            let kept = row.4.zip(row.5);
            kept.is_some_and(|(from, to)| from > range.0 || to < range.1)
        });
        let ids: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
        let mut calendars = HashMap::new();
        for (id, zone, name, _, from, to) in rows {
            let shown = Shown {
                id: stored_id(id.clone())?,
                zone,
                role: role(&name),
                kept: from.zip(to),
            };
            calendars.insert(id, shown);
        }
        let calendars = Arc::new(calendars);
        const LIMIT: i64 = MAX_EVENTS as i64 + 1;
        let single: Vec<SourceRow> = sqlx::query_as(SINGLE)
            .bind(&ids)
            .bind(range.0)
            .bind(range.1)
            .bind(LIMIT)
            .fetch_all(view.db())
            .await?;
        let recurring: Vec<SourceRow> = sqlx::query_as(RECURRING)
            .bind(&ids)
            .bind(range.1)
            .bind(LIMIT)
            .fetch_all(view.db())
            .await?;
        let mut more = recurring.len() > MAX_EVENTS;
        let mut earliest = Earliest::new(MAX_EVENTS);
        for (number, row) in single.iter().enumerate() {
            earliest.add(row.2, number);
        }
        let mut next = single.len();
        let mut sources: Vec<Source> = single.into_iter().map(|row| source(row, false)).collect();
        sources.extend(recurring.into_iter().map(|row| source(row, true)));

        // First only when everything is, and the texts of a few series at a time.
        let mut search = Search {
            state: state.clone(),
            calendars: calendars.clone(),
            range,
            earliest,
            days: Work::new(MAX_DAYS),
            unknown: HashSet::new(),
        };
        while next < sources.len() && !search.days.is_spent() {
            let (first, end) = (next, batch(&sources, next));
            let (of, events) = names(sources[first..end].iter());
            let rows: Vec<RuleRow> = sqlx::query_as(RULES)
                .bind(of)
                .bind(events)
                .bind(range.0)
                .bind(range.1)
                .bind(DAY_MS)
                .fetch_all(view.db())
                .await?;
            search = aside(move || search.follow(rows, first)).await?;
            next = end;
        }
        more |= search.days.is_spent();
        let Search {
            earliest, unknown, ..
        } = search;
        let (chosen, cut) = earliest.finish(MAX_BYTES, |number| sources[number].bytes);
        more |= cut;

        // Then what is shown, and nothing else.
        let mut starts: BTreeMap<usize, Vec<i64>> = BTreeMap::new();
        for (at, number) in chosen {
            starts.entry(number).or_default().push(at);
        }
        let (of, events) = names(starts.keys().map(|number| &sources[*number]));
        let rows: Vec<ShownRow> = sqlx::query_as(SHOWN)
            .bind(of)
            .bind(events)
            .fetch_all(view.db())
            .await?;
        let events = aside(move || {
            let starts: Vec<(usize, Vec<i64>)> = starts.into_iter().collect();
            let mut events = Vec::new();
            for (place, series, version, details) in rows {
                let Some((number, starts)) = starts.get(index(place)) else {
                    continue;
                };
                let one = &sources[*number];
                let Some(shown) = calendars.get(&one.calendar) else {
                    continue;
                };
                let stored = opened(&state, &one.calendar, &one.event, &details)?;
                let incomplete = unknown.contains(number);
                let event = shown.event(&one.event, series, version, stored, incomplete);
                if one.recurring {
                    events.extend(each_time(event, &shown.zone, starts));
                } else {
                    events.extend(starts.first().map(|at| (*at, event)));
                }
            }
            // Whole days first, then by time.
            events.sort_by(|(a, one), (b, other)| {
                let timed = |event: &Event| matches!(event.start, When::Time { .. });
                (a, timed(one), &one.event).cmp(&(b, timed(other), &other.event))
            });
            Ok(events)
        })
        .await?;
        Ok(EventList {
            events: events.into_iter().map(|(_, event)| event).collect(),
            more,
            limited,
            since,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_is_small_and_never_empty() {
        let of = |bytes| Source {
            calendar: "c".into(),
            event: "e".into(),
            bytes,
            recurring: true,
        };
        let sources = [of(BATCH / 2), of(BATCH / 2), of(1), of(5 * BATCH), of(1)];
        assert_eq!(batch(&sources, 0), 2);
        assert_eq!(batch(&sources, 2), 3);
        assert_eq!(batch(&sources, 3), 4);
        assert_eq!(batch(&sources, 4), 5);
    }
}
