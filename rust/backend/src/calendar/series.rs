//! Changes to one time of a series, to all from one on, or to all of them.
//!
//! Google knows three things: a series with its rule, one time of it that is another one than
//! the rule says, and nothing for "this and all later ones". For that the series ends before
//! that time, and a new one begins with it. The new one is made first: if it breaks off in
//! between, some times are there twice for a moment, and none is lost. Each step finds out
//! whether it was done before, so it can be repeated.
//!
//! **Others change it too**, at any moment. So a plan has every version that it relies on, and
//! [`deliver`](super::deliver) brings it to Google.
//!
//! **Google sets back** the times that were changed on their own when a series is moved, and the
//! later ones when it is cut. The clients say so before.
use super::{
    repeat::{
        Series, Work,
        rewrite::{Shift, Why, cut, leaving_out, moved},
        times,
    },
    seen::{Seen, marks, split_mark, with_mark},
    sync::{self, opened},
    wire::{Stored, instant, when, zone},
    write::{Found, Target},
};
use crate::{Ctx, Error, Result, State, connections::Trouble};
use aulora_api::{
    Id,
    calendar::{Draft, Reach, When},
};
use jiff::{Timestamp, civil::DateTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
/// The same for all that were changed on their own, whose versions a plan has.
const MAX_SINGLES: usize = 2_000;
const TOO_OLD: &str = "Somebody has changed this series since you opened it. Look at it again.";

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
    /// That of the series, if the event is one of its times that was changed on its own.
    pub series: Option<&'a str>,
    /// The mark of the single changes of the series, as the person saw them.
    pub singles: Option<&'a str>,
    pub reach: Reach,
    pub at: Option<&'a When>,
    pub draft: Option<&'a Draft>,
}

impl Ask<'_> {
    /// Whether a series with this version is the one that the person saw. Everything that is planned
    /// counts on its version, and it is read later than the event, so it can be newer.
    fn saw(&self, is_series: bool, version: &str) -> bool {
        let seen = if is_series {
            Some(self.version)
        } else {
            self.series
        };
        // One time that is an event of its own has its own version.
        seen == Some(version) || (!is_series && self.reach == Reach::One)
    }
}

/// What has to be done for it.
pub(super) enum Planned {
    /// The event itself is changed or deleted.
    Single,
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
        singles: Singles,
        new: Option<New>,
        /// The old series as it was. Nothing in a plan from before Aulora kept that.
        #[serde(default)]
        uncut: Option<Uncut>,
    },
    /// All of it goes, with these.
    Gone { singles: Singles },
}

/// When a series is, and how it repeats.
#[derive(Serialize, Deserialize)]
pub(super) struct Uncut {
    pub start: When,
    pub end: When,
    pub lines: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Moves {
    pub start: When,
    pub end: When,
    pub lines: Vec<String>,
    /// Google sets back whatever was changed on its own, also what still has a time then.
    pub singles: Singles,
}

impl Moves {
    /// Whether the series still has a time that would begin then.
    pub fn keeps(&self, calendar_zone: &str, own: i64) -> bool {
        Series::new(&self.start, &self.end, calendar_zone).is_none_or(|series| {
            let (range, mut work) = ((own, own + 1), Work::new(100_000));
            let found = times(&series, &self.lines, &[], range, 2000, &mut work);
            work.is_spent() || found.starts.contains(&own)
        })
    }
}

/// The times of a series that somebody had changed or deleted on their own when the change was
/// planned, with their versions.
#[derive(Serialize, Deserialize)]
pub(super) struct Singles {
    pub all: Vec<Single>,
    /// Between these two moments Aulora has all of them. It doesn't know about others.
    pub from: i64,
    pub to: i64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Single {
    pub id: String,
    pub version: String,
    /// It doesn't happen.
    pub cancelled: bool,
}

/// The series that goes on.
#[derive(Serialize, Deserialize)]
pub(super) struct New {
    pub id: String,
    /// With its first time.
    pub draft: Draft,
    pub lines: Vec<String>,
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

/// What is stored of a whole series, if it is still the one that the person saw. `None` if Aulora
/// doesn't have it.
pub(super) async fn stored(
    ctx: &mut Ctx,
    calendar: &Id,
    id: &str,
    version: Option<&str>,
) -> Result<Option<Stored>> {
    let version = version.map(|version| split_mark(version).0);
    match whole(ctx, calendar, id).await? {
        Some(whole) if Some(whole.version.as_str()) != version => Err(Error::conflict(TOO_OLD)),
        whole => Ok(whole.map(|whole| whole.stored)),
    }
}

/// All that were changed or deleted on their own, by when they would begin: from this moment on.
/// Google sets them back, so they have to be those that the person saw. The command can have waited
/// for long on their device, and somebody else can have changed one of them since.
async fn singles(ctx: &mut Ctx, ask: &Ask<'_>, series: &str, from: i64) -> Result<Singles> {
    let calendar = ask.calendar;
    let (since, kept_from, kept_to): (Option<i64>, Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT since, kept_from, kept_to FROM calendars WHERE id = $1")
            .bind(calendar.as_str())
            .fetch_one(ctx.db())
            .await?;
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT external_id, version, cancelled FROM calendar_events
         WHERE calendar_id = $1 AND series_id = $2 AND original_at >= $3 LIMIT $4",
    )
    .bind(calendar.as_str())
    .bind(series)
    .bind(from)
    .bind(MAX_SINGLES as i64 + 1)
    .fetch_all(ctx.db())
    .await?;
    if rows.len() > MAX_SINGLES {
        return Err(Error::invalid(
            "Too many times of this series were changed on their own. Change it in Google Calendar.",
        ));
    }
    // After they are read, so that one that comes in between is noticed too.
    let own = [calendar.as_str().to_owned()];
    let marks = marks(ctx.db(), &own, &[series.to_owned()]).await?;
    let now = with_mark("", marks.values().next());
    if split_mark(&now).1 != ask.singles {
        return Err(Error::conflict(TOO_OLD));
    }
    let all = rows.into_iter().map(|(id, version, cancelled)| Single {
        id,
        version,
        cancelled,
    });
    Ok(Singles {
        all: all.collect(),
        from: kept_from.or(since).unwrap_or(i64::MIN),
        to: kept_to.unwrap_or(i64::MAX),
    })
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

/// The start and end of a series that lasts as long as the draft, and begins at this time on
/// its clock.
fn beginning(series: &Series<'_>, draft: &Draft, local: DateTime) -> Option<(When, When)> {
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
            let zone = zone(a);
            let begins = match series.stays(local, &zone) {
                Some(at) => at,
                None => zone.to_zoned(local).ok()?.timestamp().as_millisecond(),
            };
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
    // Whoever changes the series from one that is an event of its own has seen the series too.
    if !ask.saw(is_series, &whole.version) {
        return Err(Error::conflict(TOO_OLD));
    }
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
            let singles = singles(ctx, ask, &whole.id, i64::MIN).await?;
            Plan::Gone { singles }
        }
        (Reach::All, Some(draft)) => {
            let moves = match shift(&series, original, &shown, draft)? {
                None => None,
                Some(shift) => {
                    let (start, end) = if series.at_first() == Some(original) {
                        // They have said themselves at which moment it begins.
                        (draft.start.clone(), draft.end.clone())
                    } else {
                        let first = shift.of(series.first()).ok_or_else(unknown)?;
                        beginning(&series, draft, first).ok_or_else(unknown)?
                    };
                    // Google forgets which single times were deleted when a series moves.
                    let gone = cancelled(ctx, ask.calendar, &whole.id, i64::MIN).await?;
                    let lines = leaving_out(&series, lines, &gone).map_err(refused)?;
                    let lines = lines_at(&series, &lines, shift, (&start, &end), &found.zone)?;
                    let singles = singles(ctx, ask, &whole.id, i64::MIN).await?;
                    Some(Moves {
                        start,
                        end,
                        lines,
                        singles,
                    })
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
                singles: singles(ctx, ask, &whole.id, original).await?,
                new,
                uncut: Some(Uncut {
                    start: stored.start.clone(),
                    end: stored.end.clone(),
                    lines: lines.clone(),
                }),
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

pub(super) fn original(event: &Value, calendar_zone: &str) -> Option<i64> {
    let start = when(&event["originalStartTime"], calendar_zone)?;
    instant(&start, &zone(calendar_zone))
}

pub(super) fn is_gone(event: &Value) -> bool {
    event["status"] == "cancelled"
}

pub(super) fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clocks go back in Berlin on 31 October 2027, so 2:30 comes twice.
    #[test]
    fn a_longer_series_still_begins_in_the_second_of_two_equal_hours() {
        let at = |text: &str| text.parse::<Timestamp>().unwrap().as_millisecond();
        let time = |at, zone: &str| When::Time {
            at,
            zone: zone.into(),
        };
        let hour = 3_600_000;
        let second = at("2027-10-31T02:30:00+01:00");
        let berlin = "Europe/Berlin";
        let (start, end) = (time(second, berlin), time(second + hour, berlin));
        let series = Series::new(&start, &end, berlin).unwrap();
        // Somebody makes a later week longer, or moves it.
        let week = at("2027-11-14T02:30:00+01:00");
        let shown = series.time(week).unwrap();
        let planned = |from: i64, minutes: i64, zone: &str| {
            let draft = Draft {
                title: "Night".into(),
                description: String::new(),
                location: String::new(),
                start: time(from, zone),
                end: time(from + minutes * 60_000, zone),
            };
            let shift = shift(&series, week, &shown, &draft).unwrap().unwrap();
            let first = shift.of(series.first()).unwrap();
            beginning(&series, &draft, first).unwrap()
        };
        let longer = (time(second, berlin), time(second + 2 * hour, berlin));
        assert_eq!(planned(week, 120, berlin), longer);
        let half = hour / 2;
        let moved = (
            time(second + half, berlin),
            time(second + half + hour, berlin),
        );
        assert_eq!(planned(week + half, 60, berlin), moved);
    }

    #[test]
    fn a_plan_counts_only_on_the_series_that_somebody_saw() {
        let calendar = Id::new("c").unwrap();
        let ask = |reach| Ask {
            calendar: &calendar,
            event: "e",
            version: "one",
            series: Some("all"),
            singles: None,
            reach,
            at: None,
            draft: None,
        };
        for reach in [Reach::One, Reach::Later, Reach::All] {
            // Somebody changed the series after the event was looked at.
            assert!(ask(reach).saw(true, "one") && !ask(reach).saw(true, "newer"));
            assert!(ask(reach).saw(false, "all"));
            // One time that is an event of its own is changed without the series.
            assert_eq!(ask(reach).saw(false, "newer"), reach == Reach::One);
        }
    }
}
