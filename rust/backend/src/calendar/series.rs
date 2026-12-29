//! Changes to one time of a series, to all from one on, or to all of them.
//!
//! Google knows three things: a series with its rule, one time of it that is another one than
//! the rule says, and nothing for "this and all later ones". For that the series ends before
//! that time, and a new one begins with it. The new one is made first: if it breaks off in
//! between, some times are there twice for a moment, and none is lost. Each step finds out
//! whether it was done before, so it can be repeated.
//!
//! **Others change it too**, at any moment. So nothing is changed or deleted that isn't still as
//! it was when the change was planned, and each deletion names its version. If a retry can't tell
//! what its earlier try has done, it stops there, touches nothing, and says so.
//!
//! **Google sets back** the times that were changed on their own when a series is cut or
//! moved. The clients say so before.
use super::{
    DAY_MS,
    repeat::{
        Series, Work,
        rewrite::{Shift, Why, cut, is_over, leaving_out, moved},
        times,
    },
    seen::{Seen, is_signed, same_lines, sign},
    sync::{self, opened},
    wire::{Entry, Found as Read, Stored, body, entry, instant, moment, same_time, when, zone},
    write::{CHANGED, Done, Found, GONE, Steps, Target, UNSURE, failed, holds},
};
use crate::{Ctx, Error, Result, State, connections::Trouble};
use aulora_api::{
    Id,
    calendar::{Draft, Reach, When},
};
use jiff::{Timestamp, civil::DateTime};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const UNKNOWN: &str =
    "This series repeats by a rule that Aulora doesn't know. Change it in Google Calendar.";
const DAYS: &str = "The rule of this series names its days, so Aulora can't move it to another \
     day. Change the days in Google Calendar.";
const WHOLE: &str = "Whether it takes whole days can only be changed for one time of a series.";
const ONLY_ONE: &str = "Aulora only knows this one time of the series. Change the others in \
     Google Calendar.";
pub(super) const WHICH: &str = "Say which time of the series this is about.";
/// More of them would make a rule that nobody can read.
const MAX_CANCELLED: i64 = 500;
/// The same for those that were changed on their own and have to go.
const MAX_SINGLES: usize = 200;
/// Google lists so many times of a series at once. Then those that have to go are looked for again.
const ROUNDS: usize = 8;
const REFUSED: &str = "Google doesn't take this change.";
const LEFT: &str = "The series has changed, but somebody else changed single times of it meanwhile. \
     Those are still there. Look at it in Google Calendar.";

fn refused(why: Why) -> Error {
    Error::invalid(match why {
        Why::Unknown => UNKNOWN,
        Why::Days => DAYS,
    })
}

/// What somebody wants with an event. Without a draft it is deleted.
pub(super) struct Ask<'a> {
    pub calendar: &'a Id,
    pub event: &'a str,
    pub version: &'a str,
    pub reach: Reach,
    pub at: Option<&'a When>,
    pub draft: Option<&'a Draft>,
}

/// What has to be done for it.
pub(super) enum Planned {
    /// The event itself is changed or deleted.
    Single,
    /// The whole series is deleted.
    Gone { series: String, version: String },
    Series {
        series: String,
        version: String,
        plan: Box<Plan>,
    },
}

/// Stored sealed until it is done.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Plan {
    One {
        /// When it would begin if nobody had changed it. That names it for good.
        at: i64,
        whole: bool,
        /// What it said. Nothing if it was changed before: then the version is its own and not
        /// that of the series.
        seen: Option<Seen>,
        draft: Option<Draft>,
    },
    /// The words of the draft, and where the series begins then with its lines, if it moves.
    All { draft: Draft, moves: Option<Moves> },
    Later {
        at: i64,
        /// The lines of the old series, which ends before that.
        before: Vec<String>,
        /// Those from then on that were changed on their own. They go.
        singles: Vec<Single>,
        new: Option<New>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct Moves {
    start: When,
    end: When,
    lines: Vec<String>,
    /// Those that were changed on their own and belong to no time then. They go.
    singles: Vec<Single>,
}

impl Moves {
    /// Whether the series still has a time that would begin then.
    fn keeps(&self, calendar_zone: &str, own: i64) -> bool {
        Series::new(&self.start, &self.end, calendar_zone).is_none_or(|series| {
            let (range, mut work) = ((own, own + 1), Work::new(100_000));
            let found = times(&series, &self.lines, &[], range, 2000, &mut work);
            work.is_spent() || found.starts.contains(&own)
        })
    }
}

/// One time of a series that was changed on its own, as it was when the change was planned.
#[derive(Serialize, Deserialize)]
pub(super) struct Single {
    id: String,
    version: String,
    seen: Seen,
}

/// The series that goes on.
#[derive(Serialize, Deserialize)]
pub(super) struct New {
    id: String,
    /// With its first time.
    draft: Draft,
    lines: Vec<String>,
}

/// The series of an event, as it is stored.
struct Whole {
    id: String,
    version: String,
    stored: Stored,
}

async fn whole(ctx: &mut Ctx, calendar: &Id, id: &str) -> Result<Option<Whole>> {
    let state = ctx.state.clone();
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT version, details FROM calendar_events
         WHERE calendar_id = $1 AND external_id = $2 AND recurring AND NOT cancelled",
    )
    .bind(calendar.as_str())
    .bind(id)
    .fetch_optional(ctx.db())
    .await?;
    let Some((version, details)) = row else {
        return Ok(None);
    };
    Ok(Some(Whole {
        id: id.to_owned(),
        version,
        stored: opened(&state, calendar.as_str(), id, &details)?,
    }))
}

/// What is stored of a whole series. `None` if Aulora doesn't have it.
pub(super) async fn stored(ctx: &mut Ctx, calendar: &Id, id: &str) -> Result<Option<Stored>> {
    Ok(whole(ctx, calendar, id).await?.map(|whole| whole.stored))
}

/// The times that were changed on their own and won't be there any more.
async fn singles(
    ctx: &mut Ctx,
    calendar: &Id,
    series: &str,
    goes: impl Fn(i64) -> bool,
) -> Result<Vec<Single>> {
    let state = ctx.state.clone();
    let rows: Vec<(String, i64, String, String)> = sqlx::query_as(
        "SELECT external_id, original_at, version, details FROM calendar_events
         WHERE calendar_id = $1 AND series_id = $2 AND NOT cancelled AND original_at IS NOT NULL
         ORDER BY original_at",
    )
    .bind(calendar.as_str())
    .bind(series)
    .fetch_all(ctx.db())
    .await?;
    let mut all = Vec::new();
    for (id, original_at, version, details) in rows {
        if !goes(original_at) {
            continue;
        }
        if all.len() == MAX_SINGLES {
            return Err(Error::invalid(
                "Too many times of this series were changed on their own. Change it in Google \
                 Calendar.",
            ));
        }
        let seen = Seen::of(&opened(&state, calendar.as_str(), &id, &details)?);
        all.push(Single { id, version, seen });
    }
    Ok(all)
}

/// Whether the series has a time that begins then, and nobody changed it.
pub(super) async fn has(
    ctx: &mut Ctx,
    calendar: &Id,
    id: &str,
    series: &Series<'_>,
    lines: &[String],
    at: i64,
) -> Result<bool> {
    let mut work = Work::new(400_000);
    let range = (at, at.saturating_add(1));
    if !times(series, lines, &[], range, 2000, &mut work)
        .starts
        .contains(&at)
    {
        return Ok(false);
    }
    let changed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM calendar_events
            WHERE calendar_id = $1 AND series_id = $2 AND original_at = $3)",
    )
    .bind(calendar.as_str())
    .bind(id)
    .bind(at)
    .fetch_one(ctx.db())
    .await?;
    Ok(!changed)
}

/// This moment on the clock of an event that says `when` like this.
fn on_clock(when: &When) -> Option<DateTime> {
    Some(match when {
        When::Day { date } => date.parse::<jiff::civil::Date>().ok()?.at(0, 0, 0, 0),
        When::Time { at, zone: name } => {
            zone(name).to_datetime(Timestamp::from_millisecond(*at).ok()?)
        }
    })
}

/// The start and end of something that lasts as long as the draft, and begins at this time on
/// its clock.
fn beginning(draft: &Draft, local: DateTime) -> Option<(When, When)> {
    match (&draft.start, &draft.end) {
        (When::Day { .. }, When::Day { .. }) => {
            let (from, to) = (on_clock(&draft.start)?, on_clock(&draft.end)?);
            let days = from.date().until(to.date()).ok()?;
            let day = |date: jiff::civil::Date| When::Day {
                date: date.to_string(),
            };
            let first = local.date();
            Some((day(first), day(first.checked_add(days).ok()?)))
        }
        (
            When::Time { at: from, zone: a },
            When::Time {
                at: to,
                zone: other,
            },
        ) => {
            let begins = zone(a).to_zoned(local).ok()?.timestamp().as_millisecond();
            let time = |at, zone: &String| When::Time {
                at,
                zone: zone.clone(),
            };
            Some((time(begins, a), time(begins + (to - from), other)))
        }
        _ => None,
    }
}

/// How a draft moves the times of a series.
fn shift(
    series: &Series<'_>,
    original: i64,
    shown: &(When, When),
    draft: &Draft,
) -> Result<Option<Shift>> {
    if (&draft.start, &draft.end) == (&shown.0, &shown.1) {
        return Ok(None);
    }
    let is_whole = |when: &When| matches!(when, When::Day { .. });
    if is_whole(&draft.start) != is_whole(&shown.0) {
        return Err(Error::invalid(WHOLE));
    }
    let old = series.local(original);
    let shift = old.zip(on_clock(&draft.start));
    let shift = shift.and_then(|(old, new)| Shift::between(old, new));
    shift.map(Some).ok_or_else(|| refused(Why::Unknown))
}

/// The lines of a series that begins at another time now.
fn lines_at(
    series: &Series<'_>,
    lines: &[String],
    shift: Shift,
    (start, end): (&When, &When),
    calendar_zone: &str,
) -> Result<Vec<String>> {
    let to = Series::new(start, end, calendar_zone).ok_or_else(|| refused(Why::Unknown))?;
    moved(series, lines, shift, &to).map_err(refused)
}

/// Finds out what a change means. `found` is the event that the person saw.
pub(super) async fn plan(ctx: &mut Ctx, ask: &Ask<'_>, found: &Found) -> Result<Planned> {
    let is_series = !found.stored.recurrence.is_empty();
    let whole = match &found.series {
        Some(id) => whole(ctx, ask.calendar, id).await?,
        None if is_series => whole(ctx, ask.calendar, ask.event).await?,
        None => None,
    };
    let Some(whole) = whole else {
        return match ask.reach {
            Reach::One => Ok(Planned::Single),
            _ if found.series.is_some() => Err(Error::invalid(ONLY_ONE)),
            _ => Err(Error::invalid("This event doesn't repeat.")),
        };
    };
    let stored = &whole.stored;
    let unknown = || refused(Why::Unknown);
    let series = Series::new(&stored.start, &stored.end, &found.zone).ok_or_else(unknown)?;
    let lines = &stored.recurrence;
    let original = if is_series {
        let at = ask.at.and_then(|at| instant(at, &zone(&found.zone)));
        let at = at.ok_or_else(|| Error::invalid(WHICH))?;
        if !has(ctx, ask.calendar, &whole.id, &series, lines, at).await? {
            return Err(Error::conflict(
                "This time of the series has changed meanwhile. Look at it again.",
            ));
        }
        at
    } else {
        found.original_at.ok_or_else(unknown)?
    };
    let shown = if is_series {
        series.time(original).ok_or_else(unknown)?
    } else {
        (found.stored.start.clone(), found.stored.end.clone())
    };
    let is_first = series.at_first().is_some_and(|first| original <= first);
    let reach = match ask.reach {
        // There are no earlier ones.
        Reach::Later if is_first => Reach::All,
        reach => reach,
    };
    let plan = match (reach, ask.draft) {
        // One that was changed before is an event of its own.
        (Reach::One, Some(_)) if !is_series => return Ok(Planned::Single),
        (Reach::One, draft) => {
            let version = if is_series {
                whole.version.as_str()
            } else {
                ask.version
            };
            return Ok(Planned::Series {
                series: whole.id.clone(),
                version: version.to_owned(),
                plan: Box::new(Plan::One {
                    at: original,
                    whole: matches!(stored.start, When::Day { .. }),
                    seen: is_series.then(|| Seen::at(stored, shown)),
                    draft: draft.cloned(),
                }),
            });
        }
        (Reach::All, None) => {
            return Ok(Planned::Gone {
                series: whole.id,
                version: whole.version,
            });
        }
        (Reach::All, Some(draft)) => {
            let moves = match shift(&series, original, &shown, draft)? {
                None => None,
                Some(shift) => {
                    let first = shift.of(series.first()).ok_or_else(unknown)?;
                    let (start, end) = beginning(draft, first).ok_or_else(unknown)?;
                    // Google forgets which single times were deleted when a series moves.
                    let gone = cancelled(ctx, ask.calendar, &whole.id, i64::MIN).await?;
                    let lines = leaving_out(&series, lines, &gone).map_err(refused)?;
                    let lines = lines_at(&series, &lines, shift, (&start, &end), &found.zone)?;
                    let mut moves = Moves {
                        start,
                        end,
                        lines,
                        singles: Vec::new(),
                    };
                    let goes = |own| !moves.keeps(&found.zone, own);
                    moves.singles = singles(ctx, ask.calendar, &whole.id, goes).await?;
                    Some(moves)
                }
            };
            Plan::All {
                draft: draft.clone(),
                moves,
            }
        }
        (Reach::Later, draft) => {
            if !stored.own {
                return Err(Error::invalid(
                    "Only the organizer can change this time and all later ones.",
                ));
            }
            let cancelled = cancelled(ctx, ask.calendar, &whole.id, original).await?;
            let cut = cut(&series, lines, original, &cancelled).map_err(refused)?;
            let new = match draft {
                None => None,
                Some(draft) => Some(new(
                    ctx, &series, original, &shown, draft, cut.after, found,
                )?),
            };
            let goes = |own| own >= original;
            Plan::Later {
                at: original,
                before: cut.before,
                singles: singles(ctx, ask.calendar, &whole.id, goes).await?,
                new,
            }
        }
    };
    Ok(Planned::Series {
        series: whole.id,
        version: whole.version,
        plan: Box::new(plan),
    })
}

/// The series that goes on with this draft.
fn new(
    ctx: &mut Ctx,
    series: &Series<'_>,
    original: i64,
    shown: &(When, When),
    draft: &Draft,
    lines: Vec<String>,
    found: &Found,
) -> Result<New> {
    let mut draft = draft.clone();
    let lines = match shift(series, original, shown, &draft)? {
        None => {
            // One that was moved on its own says nothing about the others.
            let usual = series.time(original);
            (draft.start, draft.end) = usual.ok_or_else(|| refused(Why::Unknown))?;
            lines
        }
        Some(shift) => {
            let times = (&draft.start, &draft.end);
            // Its rule goes on from the time that it is cut at.
            lines_at(&series.from(original), &lines, shift, times, &found.zone)?
        }
    };
    Ok(New {
        // Google takes digits and the letters up to `v`. Ours are hexadecimal.
        id: ctx.new_id().to_string(),
        draft,
        lines,
    })
}

/// The times from this one on that don't happen.
async fn cancelled(ctx: &mut Ctx, calendar: &Id, series: &str, at: i64) -> Result<Vec<i64>> {
    let found: Vec<i64> = sqlx::query_scalar(
        "SELECT original_at FROM calendar_events
         WHERE calendar_id = $1 AND series_id = $2 AND cancelled AND original_at >= $3
         ORDER BY original_at LIMIT $4",
    )
    .bind(calendar.as_str())
    .bind(series)
    .bind(at)
    .bind(MAX_CANCELLED + 1)
    .fetch_all(ctx.db())
    .await?;
    if found.len() as i64 > MAX_CANCELLED {
        return Err(refused(Why::Unknown));
    }
    Ok(found)
}

/// One time of a series, by when it would begin. `None` if the series has none then.
pub(super) async fn instance(
    state: &State,
    target: &Target<'_>,
    (at, whole): (i64, bool),
    calendar_zone: &str,
) -> Result<Option<Value>, Trouble> {
    let time = Timestamp::from_millisecond(at).map_err(|_| Trouble::Refused(400))?;
    let text = if whole {
        zone(calendar_zone).to_datetime(time).date().to_string()
    } else {
        time.to_string()
    };
    let path = format!(
        "/calendars/{}/events/{}/instances?showDeleted=true&originalStart={}",
        sync::encode(target.calendar),
        sync::encode(target.event),
        sync::encode(&text)
    );
    let value = match sync::read(state, target.connection, &path).await {
        Ok(value) => value,
        Err(Trouble::Refused(404 | 410)) => return Ok(None),
        Err(trouble) => return Err(trouble),
    };
    let found = value["items"].as_array().into_iter().flatten();
    let mut found = found.filter(|one| original(one, calendar_zone) == Some(at));
    Ok(found.next().cloned())
}

fn original(event: &Value, calendar_zone: &str) -> Option<i64> {
    let start = when(&event["originalStartTime"], calendar_zone)?;
    instant(&start, &zone(calendar_zone))
}

fn is_gone(event: &Value) -> bool {
    event["status"] == "cancelled"
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

pub(super) async fn deliver(
    state: &State,
    target: &Target<'_>,
    version: Option<&str>,
    calendar_zone: &str,
    plan: &Plan,
    steps: &mut Steps<'_>,
) -> Result<Done, Trouble> {
    match plan {
        Plan::One {
            at,
            whole,
            seen,
            draft,
        } => {
            let one = (*at, *whole);
            let Some(there) = instance(state, target, one, calendar_zone).await? else {
                return failed(GONE);
            };
            match draft {
                None if is_gone(&there) => return Ok(Done::with(there)),
                Some(_) if is_gone(&there) => return failed(GONE),
                // We did it, and the answer got lost.
                Some(draft)
                    if holds(&there, calendar_zone, draft) || is_signed(&there, steps.id()) =>
                {
                    return Ok(Done::with(there));
                }
                _ => {}
            }
            let current = text(&there, "etag");
            let is_same = match seen {
                None => version == Some(current.as_str()),
                // Somebody can have changed this time alone, and then the series is still the
                // same.
                Some(seen) => {
                    let found = read(&there, calendar_zone);
                    let series = target.get(state).await?;
                    found.is_some_and(|found| seen.is(&found.stored, None))
                        && series.is_some_and(|series| version == series["etag"].as_str())
                }
            };
            if !is_same {
                return failed(CHANGED);
            }
            let id = text(&there, "id");
            let target = target.other(&id);
            let done = match draft {
                Some(draft) => {
                    let mut value = body(draft, true)?;
                    sign(&mut value, steps.id());
                    let done = target.patch(state, &value, Some(&current)).await;
                    done.map(Done::with)
                }
                None => target.delete(state, Some(&current)).await.map(|()| {
                    let mut gone = there;
                    gone["status"] = "cancelled".into();
                    Done::with(gone)
                }),
            };
            match done {
                Err(Trouble::Refused(404 | 410)) => failed(GONE),
                Err(Trouble::Refused(412)) => failed(CHANGED),
                done => done,
            }
        }
        Plan::All { draft, moves } => {
            all(
                state,
                target,
                version,
                calendar_zone,
                (draft, moves.as_ref()),
                steps,
            )
            .await
        }
        Plan::Later {
            at,
            before,
            singles,
            new,
        } => {
            let cut = Cutting {
                at: *at,
                before,
                singles,
                new: new.as_ref(),
            };
            later(state, target, version, calendar_zone, &cut, steps).await
        }
    }
}

fn read(event: &Value, calendar_zone: &str) -> Option<Box<Read>> {
    match entry(event, calendar_zone) {
        Some(Entry::Event(found)) => Some(found),
        _ => None,
    }
}

/// Changes a whole series.
async fn all(
    state: &State,
    target: &Target<'_>,
    version: Option<&str>,
    calendar_zone: &str,
    (draft, moves): (&Draft, Option<&Moves>),
    steps: &Steps<'_>,
) -> Result<Done, Trouble> {
    let mut value = json!({
        "summary": draft.title,
        "description": draft.description,
        "location": draft.location,
    });
    sign(&mut value, steps.id());
    let gone = moves.map(|moves| Leaving {
        around: state.now(),
        stays: Box::new(move |own| moves.keeps(calendar_zone, own)),
        singles: &moves.singles,
        new: Some(draft),
    });
    if let Some(moves) = moves {
        value["start"] = moment(&moves.start, true)?;
        value["end"] = moment(&moves.end, true)?;
        value["recurrence"] = json!(moves.lines);
    }
    if let Some(gone) = &gone {
        let Some(series) = target.get(state).await?.filter(|series| !is_gone(series)) else {
            return failed(GONE);
        };
        if version == series["etag"].as_str()
            && !gone
                .is_as_planned(state, target, calendar_zone, &series)
                .await?
        {
            return failed(CHANGED);
        }
    }
    let event = match target.patch(state, &value, version).await {
        Ok(event) => event,
        Err(Trouble::Refused(404 | 410)) => return failed(GONE),
        // Someone else changed it, or we did and the answer got lost.
        Err(Trouble::Refused(412)) => {
            let Some(event) = target.get(state).await?.filter(|event| !is_gone(event)) else {
                return failed(GONE);
            };
            let is_ours = is_signed(&event, steps.id());
            let is_done = has_all(&event, calendar_zone, draft, moves);
            match moves {
                None if is_ours || is_done => event,
                Some(_) if is_ours && is_done => event,
                // It arrived, and somebody changed it since. Which times belong to it now is
                // theirs to say.
                Some(_) if is_ours => return failed(UNSURE),
                _ => return failed(CHANGED),
            }
        }
        Err(trouble) => return Err(trouble),
    };
    if let Some(gone) = &gone
        && !clean(state, target, calendar_zone, &event, gone).await?
    {
        return failed(LEFT);
    }
    Ok(Done::with(event))
}

/// Whether a whole series is already as somebody wanted it, with the way it repeats.
fn has_all(event: &Value, calendar_zone: &str, draft: &Draft, moves: Option<&Moves>) -> bool {
    let Some(found) = read(event, calendar_zone) else {
        return false;
    };
    let stored = &found.stored;
    let (start, end) = moves.map_or((&stored.start, &stored.end), |moves| {
        (&moves.start, &moves.end)
    });
    let repeats = moves.is_none_or(|moves| {
        same_lines(&stored.recurrence, &moves.lines)
            && zone_of(&stored.start) == zone_of(&moves.start)
    });
    repeats
        && stored.is(&Draft {
            start: start.clone(),
            end: end.clone(),
            ..draft.clone()
        })
}

/// A series in another zone has other times in another half of the year.
fn zone_of(when: &When) -> Option<&str> {
    match when {
        When::Day { .. } => None,
        When::Time { zone, .. } => Some(zone),
    }
}

/// The new one of a series that was cut, if it is still just as we made it.
async fn as_made(
    state: &State,
    next: &Target<'_>,
    new: &New,
    calendar_zone: &str,
    version: Option<&str>,
) -> Result<Made, Trouble> {
    let Some(there) = next.get(state).await?.filter(|there| !is_gone(there)) else {
        return Ok(Made::Gone);
    };
    let etag = text(&there, "etag");
    let is_same = match version {
        Some(version) => version == etag,
        None => is_new(&there, calendar_zone, new),
    };
    Ok(if is_same {
        Made::Same(etag)
    } else {
        Made::Other
    })
}

enum Made {
    Gone,
    /// With its version.
    Same(String),
    /// Somebody changed it, or nobody can tell.
    Other,
}

fn is_new(there: &Value, calendar_zone: &str, new: &New) -> bool {
    read(there, calendar_zone).is_some_and(|found| {
        found.stored.is(&new.draft) && same_lines(&found.stored.recurrence, &new.lines)
    })
}

/// Nobody may be left with both series, so the new one goes again. It only does if the old one
/// was surely not cut, and if nobody has changed the new one. `why` is why nothing came of it.
async fn undo(
    state: &State,
    next: Option<(&Target<'_>, &New)>,
    calendar_zone: &str,
    steps: &mut Steps<'_>,
    why: &str,
) -> Result<Done, Trouble> {
    if let Some((next, new)) = next {
        match as_made(state, next, new, calendar_zone, steps.made()).await? {
            Made::Gone => {}
            Made::Other => return failed(UNSURE),
            Made::Same(version) => match next.delete(state, Some(&version)).await {
                Ok(()) => {}
                Err(Trouble::Refused(412)) => return failed(UNSURE),
                Err(trouble) => return Err(trouble),
            },
        }
    }
    steps.forget();
    failed(why)
}

/// What there is to do for all times from one on.
struct Cutting<'a> {
    at: i64,
    before: &'a [String],
    singles: &'a [Single],
    new: Option<&'a New>,
}

/// Ends a series before one of its times, and lets the new one go on.
async fn later(
    state: &State,
    target: &Target<'_>,
    version: Option<&str>,
    calendar_zone: &str,
    cut: &Cutting<'_>,
    steps: &mut Steps<'_>,
) -> Result<Done, Trouble> {
    let other = cut.new.map(|new| target.other(&new.id));
    let next = other.as_ref().zip(cut.new);
    let Some(series) = target.get(state).await?.filter(|series| !is_gone(series)) else {
        // If the old one was cut before it went, then the new one is all that is left.
        if next.is_some() && steps.is_cutting() {
            return failed(UNSURE);
        }
        return undo(state, next, calendar_zone, steps, GONE).await;
    };
    let gone = Leaving {
        around: cut.at,
        stays: Box::new(move |own| own < cut.at),
        singles: cut.singles,
        new: None,
    };
    let is_cut = read(&series, calendar_zone).is_some_and(|found| {
        let stored = &found.stored;
        let own = Series::new(&stored.start, &stored.end, calendar_zone);
        own.is_some_and(|own| is_over(&own, &stored.recurrence, cut.at))
    });
    let is_ours = is_signed(&series, steps.id());
    let mut out = Vec::new();
    let series = if version == series["etag"].as_str() {
        if !gone
            .is_as_planned(state, target, calendar_zone, &series)
            .await?
        {
            return undo(state, next, calendar_zone, steps, CHANGED).await;
        }
        let mut made = None;
        if let Some((next, new)) = next {
            let mut value = go_on(&series, new)?;
            sign(&mut value, steps.id());
            let Some((there, is_fresh)) = next.create(state, &value).await? else {
                return failed(GONE);
            };
            // One from an earlier try can be another one by now, and then nobody takes it back.
            let is_known = is_fresh || is_new(&there, calendar_zone, new);
            made = is_known.then(|| text(&there, "etag"));
            out.push(there);
        }
        steps.cut(made).await?;
        let mut value = json!({ "recurrence": cut.before });
        sign(&mut value, steps.id());
        match target.patch(state, &value, version).await {
            Ok(series) => series,
            // So it wasn't cut.
            Err(Trouble::Refused(status)) => {
                let why = match status {
                    404 | 410 => GONE,
                    412 => CHANGED,
                    _ => REFUSED,
                };
                return undo(state, next, calendar_zone, steps, why).await;
            }
            Err(trouble) => return Err(trouble),
        }
    } else if is_cut && (is_ours || next.is_none()) {
        // We did it, and the answer got lost. If the new one is gone too, somebody wanted that.
        if let Some((next, _)) = next {
            let there = next.get(state).await?;
            out.extend(there.filter(|there| !is_gone(there)));
        }
        series
    } else if next.is_some() && steps.is_cutting() && (is_cut || is_ours) {
        // Both can be ours, with a change by somebody else since.
        return failed(UNSURE);
    } else {
        // The old one goes on, so the new one is one too many.
        return undo(state, next, calendar_zone, steps, CHANGED).await;
    };
    if !clean(state, target, calendar_zone, &series, &gone).await? {
        return failed(LEFT);
    }
    out.push(series);
    let events = out
        .into_iter()
        .map(|event| (text(&event, "id"), Some(event)));
    Ok(Done::Made(events.collect()))
}

/// Everything that a series says besides its times and what somebody changed. Guests are asked
/// again, because Google takes no answer from anybody else.
fn go_on(series: &Value, new: &New) -> Result<Value> {
    const SAME: [&str; 11] = [
        "colorId",
        "visibility",
        "transparency",
        "reminders",
        "guestsCanInviteOthers",
        "guestsCanModify",
        "guestsCanSeeOtherGuests",
        "anyoneCanAddSelf",
        "source",
        "attachments",
        "status",
    ];
    const GUEST: [&str; 5] = [
        "email",
        "displayName",
        "optional",
        "additionalGuests",
        "resource",
    ];
    let pick = |from: &Value, names: &[&str]| {
        let kept = names.iter().filter(|name| !from[**name].is_null());
        let kept = kept.map(|name| ((*name).to_owned(), from[*name].clone()));
        Value::Object(kept.collect())
    };
    let mut value = pick(series, &SAME);
    let changed = body(&new.draft, false)?;
    for (name, part) in changed.as_object().into_iter().flatten() {
        value[name.as_str()] = part.clone();
    }
    value["recurrence"] = json!(new.lines);
    if let Some(guests) = series["attendees"].as_array() {
        let guests = guests.iter().map(|guest| {
            let mut kept = pick(guest, &GUEST);
            if guest["self"] == true {
                kept["responseStatus"] = guest["responseStatus"].clone();
            }
            kept
        });
        value["attendees"] = guests.collect();
    }
    let conference = &series["conferenceData"];
    if conference["conferenceSolution"]["key"]["type"] == "hangoutsMeet" {
        // Google warns of one meeting room for two events.
        value["conferenceData"] = json!({"createRequest": {
            "requestId": new.id, "conferenceSolutionKey": {"type": "hangoutsMeet"}}});
    } else if !conference.is_null() {
        value["conferenceData"] = conference.clone();
    }
    Ok(value)
}

/// The times that a series doesn't have any more after a change.
struct Leaving<'a> {
    /// Around when they are.
    around: i64,
    /// Whether one that would begin then still belongs to the series.
    stays: Box<dyn Fn(i64) -> bool + Send + Sync + 'a>,
    /// Those that were changed on their own, as they were when this was planned.
    singles: &'a [Single],
    new: Option<&'a Draft>,
}

impl Leaving<'_> {
    /// Those that are at Google now.
    async fn list(
        &self,
        state: &State,
        target: &Target<'_>,
        calendar_zone: &str,
    ) -> Result<Vec<Value>, Trouble> {
        // One that was moved to an earlier day still belongs to the later ones.
        let from = Timestamp::from_millisecond(self.around - 366 * DAY_MS)
            .map_err(|_| Trouble::Refused(400))?;
        let path = format!(
            "/calendars/{}/events/{}/instances?maxResults=2500&timeMin={}",
            sync::encode(target.calendar),
            sync::encode(target.event),
            sync::encode(&from.to_string())
        );
        let mut value = match sync::read(state, target.connection, &path).await {
            Ok(value) => value,
            // Nothing is left of it at all.
            Err(Trouble::Refused(404 | 410)) => return Ok(Vec::new()),
            Err(trouble) => return Err(trouble),
        };
        let Some(Value::Array(mut all)) = value.get_mut("items").map(Value::take) else {
            return Ok(Vec::new());
        };
        all.retain(|one| {
            !is_gone(one) && original(one, calendar_zone).is_some_and(|own| !(self.stays)(own))
        });
        Ok(all)
    }

    /// Whether one that was changed on its own is still the one that this was planned with.
    fn knows(&self, one: &Value, calendar_zone: &str) -> bool {
        let known = self.singles.iter().find(|known| one["id"] == *known.id);
        known.is_some_and(|known| {
            one["etag"] == *known.version
                || read(one, calendar_zone)
                    .is_some_and(|found| known.seen.is(&found.stored, self.new))
        })
    }

    /// Whether nobody has changed one of them since the plan. Ask while the series is the old one.
    async fn is_as_planned(
        &self,
        state: &State,
        target: &Target<'_>,
        calendar_zone: &str,
        series: &Value,
    ) -> Result<bool, Trouble> {
        let Some(series) = read(series, calendar_zone) else {
            return Ok(false);
        };
        let all = self.list(state, target, calendar_zone).await?;
        Ok(all.iter().all(|one| {
            self.knows(one, calendar_zone) || is_usual(one, &series.stored, calendar_zone)
        }))
    }
}

/// Whether one time of a series says just what the series says.
fn is_usual(one: &Value, series: &Stored, calendar_zone: &str) -> bool {
    let Some(found) = read(one, calendar_zone) else {
        return false;
    };
    let Some(start) = when(&one["originalStartTime"], calendar_zone) else {
        return false;
    };
    let own = &found.stored;
    let words = |stored: &Stored| {
        let all = [&stored.title, &stored.description, &stored.location];
        all.map(|text| text.clone().unwrap_or_default())
    };
    same_time(&own.start, &start) && length(own) == length(series) && words(own) == words(series)
}

/// How long it takes, in days or in seconds.
fn length(stored: &Stored) -> Option<i64> {
    match (&stored.start, &stored.end) {
        (When::Time { at, .. }, When::Time { at: end, .. }) => Some(end / 1000 - at / 1000),
        (start, end) => {
            let (from, to) = (on_clock(start)?.date(), on_clock(end)?.date());
            Some(i64::from(from.until(to).ok()?.get_days()))
        }
    }
}

/// Removes times that were changed on their own and are no longer those of the series. `series`
/// is how our change left it. As soon as it is another one, nothing more is removed. Says whether
/// none is left.
async fn clean(
    state: &State,
    target: &Target<'_>,
    calendar_zone: &str,
    series: &Value,
    gone: &Leaving<'_>,
) -> Result<bool, Trouble> {
    let Some(ours) = read(series, calendar_zone) else {
        return Ok(false);
    };
    let mut skipped: Vec<String> = Vec::new();
    for _ in 0..ROUNDS {
        let mut left = gone.list(state, target, calendar_zone).await?;
        left.retain(|one| skipped.iter().all(|id| one["id"] != *id));
        if left.is_empty() {
            return Ok(skipped.is_empty());
        }
        for one in left {
            let id = text(&one, "id");
            if !gone.knows(&one, calendar_zone) {
                skipped.push(id);
                continue;
            }
            let now = target.get(state).await?;
            let is_ours = now
                .and_then(|now| read(&now, calendar_zone))
                .is_some_and(|now| {
                    same_time(&now.stored.start, &ours.stored.start)
                        && zone_of(&now.stored.start) == zone_of(&ours.stored.start)
                        && same_lines(&now.stored.recurrence, &ours.stored.recurrence)
                });
            if !is_ours {
                return Ok(false);
            }
            let version = text(&one, "etag");
            match target.other(&id).delete(state, Some(&version)).await {
                Ok(()) => {}
                Err(Trouble::Refused(412)) => skipped.push(id),
                Err(trouble) => return Err(trouble),
            }
        }
    }
    Ok(false)
}
