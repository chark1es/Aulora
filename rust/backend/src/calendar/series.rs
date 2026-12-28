//! Changes to one time of a series, to all from one on, or to all of them.
//!
//! Google knows three things: a series with its rule, one time of it that is another one than
//! the rule says, and nothing for "this and all later ones". For that the series ends before
//! that time, and a new one begins with it. The new one is made first: if it breaks off in
//! between, some times are there twice for a moment, and none is lost. Each step finds out
//! whether it was done before, so it can be repeated.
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
    sync::{self, opened},
    wire::{Entry, Found as Read, Stored, body, entry, instant, moment, when, zone},
    write::{CHANGED, Done, Found, GONE, Target, failed, holds},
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
/// Times that were changed on their own are removed in rounds of this many.
const ROUNDS: usize = 8;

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
        /// It was changed before, so the version is its own and not that of the series.
        own: bool,
        draft: Option<Draft>,
    },
    /// The words of the draft, and where the series begins then with its lines, if it moves.
    All { draft: Draft, moves: Option<Moves> },
    Later {
        at: i64,
        /// The lines of the old series, which ends before that.
        before: Vec<String>,
        new: Option<New>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct Moves {
    start: When,
    end: When,
    lines: Vec<String>,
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
                    own: !is_series,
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
                    Some(Moves { start, end, lines })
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
            Plan::Later {
                at: original,
                before: cut.before,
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
) -> Result<Done, Trouble> {
    match plan {
        Plan::One {
            at,
            whole,
            own,
            draft,
        } => {
            let one = (*at, *whole);
            let seen = version.filter(|_| *own);
            let Some(there) = instance(state, target, one, calendar_zone).await? else {
                return failed(GONE);
            };
            let id = text(&there, "id");
            match draft {
                None if is_gone(&there) => return Ok(Done::with(there)),
                Some(_) if is_gone(&there) => return failed(GONE),
                Some(draft) if holds(&there, calendar_zone, draft) => {
                    return Ok(Done::with(there));
                }
                _ => {}
            }
            let current = text(&there, "etag");
            // One that nobody changed says what the series says.
            let is_same = match seen {
                Some(seen) => seen == current,
                None => {
                    let series = target.get(state).await?;
                    series.is_some_and(|series| Some(text(&series, "etag").as_str()) == version)
                }
            };
            if !is_same {
                return failed(CHANGED);
            }
            let target = target.other(&id);
            let done = match draft {
                Some(draft) => target
                    .patch(state, &body(draft, true)?, Some(&current))
                    .await
                    .map(Done::with),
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
            let mut value = json!({
                "summary": draft.title,
                "description": draft.description,
                "location": draft.location,
            });
            if let Some(moves) = moves {
                value["start"] = moment(&moves.start, true)?;
                value["end"] = moment(&moves.end, true)?;
                value["recurrence"] = json!(moves.lines);
            }
            let event = match target.patch(state, &value, version).await {
                Ok(event) => event,
                Err(Trouble::Refused(404 | 410)) => return failed(GONE),
                // Someone else changed it, or we did and the answer got lost.
                Err(Trouble::Refused(412)) => match target.get(state).await? {
                    Some(event) if has_all(&event, calendar_zone, draft, moves.as_ref()) => event,
                    Some(_) => return failed(CHANGED),
                    None => return failed(GONE),
                },
                Err(trouble) => return Err(trouble),
            };
            if let Some(moves) = moves {
                // Those that were changed on their own belong to times that aren't there now.
                let series = Series::new(&moves.start, &moves.end, calendar_zone);
                let stays = |own: i64| {
                    series.as_ref().is_none_or(|series| {
                        let (range, mut work) = ((own, own + 1), Work::new(100_000));
                        let found = times(series, &moves.lines, &[], range, 2000, &mut work);
                        work.is_spent() || found.starts.contains(&own)
                    })
                };
                clean(state, target, calendar_zone, state.now(), &stays).await?;
            }
            Ok(Done::with(event))
        }
        Plan::Later { at, before, new } => {
            later(
                state,
                target,
                version,
                calendar_zone,
                *at,
                before,
                new.as_ref(),
            )
            .await
        }
    }
}

fn read(event: &Value, calendar_zone: &str) -> Option<Box<Read>> {
    match entry(event, calendar_zone) {
        Some(Entry::Event(found)) => Some(found),
        _ => None,
    }
}

/// Whether a whole series is already as somebody wanted it.
fn has_all(event: &Value, calendar_zone: &str, draft: &Draft, moves: Option<&Moves>) -> bool {
    let Some(found) = read(event, calendar_zone) else {
        return false;
    };
    let stored = &found.stored;
    let (start, end) = moves.map_or((&stored.start, &stored.end), |moves| {
        (&moves.start, &moves.end)
    });
    stored.is(&Draft {
        start: start.clone(),
        end: end.clone(),
        ..draft.clone()
    })
}

/// Nobody may be left with both series.
async fn undo(state: &State, next: Option<&Target<'_>>) -> Result<(), Trouble> {
    match next {
        Some(next) => next.delete(state, None).await,
        None => Ok(()),
    }
}

/// Ends a series before one of its times, and lets the new one go on.
async fn later(
    state: &State,
    target: &Target<'_>,
    version: Option<&str>,
    calendar_zone: &str,
    at: i64,
    before: &[String],
    new: Option<&New>,
) -> Result<Done, Trouble> {
    let next = new.map(|new| target.other(&new.id));
    let Some(series) = target.get(state).await?.filter(|series| !is_gone(series)) else {
        undo(state, next.as_ref()).await?;
        return failed(GONE);
    };
    let is_cut = read(&series, calendar_zone).is_some_and(|found| {
        let stored = &found.stored;
        let own = Series::new(&stored.start, &stored.end, calendar_zone);
        own.is_some_and(|own| is_over(&own, &stored.recurrence, at))
    });
    let mut out = Vec::new();
    if is_cut {
        // We did it, and the answer got lost. Then the new one is there. Otherwise somebody
        // else ended the series.
        if let Some(next) = &next {
            match next.get(state).await? {
                Some(there) if !is_gone(&there) => out.push(there),
                _ => return failed(CHANGED),
            }
        }
        out.push(series);
    } else {
        if version != Some(text(&series, "etag").as_str()) {
            undo(state, next.as_ref()).await?;
            return failed(CHANGED);
        }
        if let (Some(next), Some(new)) = (&next, new) {
            match next.insert(state, &go_on(&series, new)?).await? {
                Some(there) => out.push(there),
                None => return failed(GONE),
            }
        }
        let value = json!({ "recurrence": before });
        match target.patch(state, &value, version).await {
            Ok(series) => out.push(series),
            Err(Trouble::Refused(status)) => {
                undo(state, next.as_ref()).await?;
                return match status {
                    404 | 410 => failed(GONE),
                    412 => failed(CHANGED),
                    status => Err(Trouble::Refused(status)),
                };
            }
            Err(trouble) => return Err(trouble),
        }
    }
    clean(state, target, calendar_zone, at, &|own| own < at).await?;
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

/// Removes times that were changed on their own and are no longer those of the series. `at` is
/// around where they are, and `stays` knows the others by when they would begin.
async fn clean(
    state: &State,
    target: &Target<'_>,
    calendar_zone: &str,
    at: i64,
    stays: &(dyn Fn(i64) -> bool + Sync),
) -> Result<(), Trouble> {
    // One that was moved to an earlier day still belongs to the later ones.
    let from = Timestamp::from_millisecond(at - 366 * DAY_MS).map_err(|_| Trouble::Refused(400))?;
    let path = format!(
        "/calendars/{}/events/{}/instances?maxResults=2500&timeMin={}",
        sync::encode(target.calendar),
        sync::encode(target.event),
        sync::encode(&from.to_string())
    );
    for _ in 0..ROUNDS {
        let value = match sync::read(state, target.connection, &path).await {
            Ok(value) => value,
            // Nothing is left of it at all.
            Err(Trouble::Refused(404 | 410)) => return Ok(()),
            Err(trouble) => return Err(trouble),
        };
        let all = value["items"].as_array().into_iter().flatten();
        let left = all.filter(|one| !is_gone(one));
        let left = left.filter(|one| original(one, calendar_zone).is_some_and(|own| !stays(own)));
        let left: Vec<String> = left.map(|one| text(one, "id")).collect();
        if left.is_empty() {
            return Ok(());
        }
        for id in left {
            target.other(&id).delete(state, None).await?;
        }
    }
    Ok(())
}
