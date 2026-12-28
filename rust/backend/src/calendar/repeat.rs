//! When a series happens: RRULE, RDATE and EXDATE of RFC 5545, as far as
//! calendars use them. A rule with a part that isn't known here is reported, so
//! that nobody takes the times that are missing for free ones.
use super::wire::{instant, midnight, zone};
use aulora_api::calendar::When;
use jiff::{
    Span, Timestamp,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};

/// A daily event reaches a hundred years with it.
const MAX_PERIODS: i64 = 40_000;

/// One time of the series.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Time {
    pub start: When,
    pub end: When,
    pub starts_at: i64,
    pub ends_at: i64,
}

#[derive(Debug, Default)]
pub(super) struct Times {
    /// In order, without a double.
    pub times: Vec<Time>,
    /// The rule has something that isn't understood.
    pub unknown: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Copy, Debug)]
enum Until {
    Day(Date),
    Local(DateTime),
    Moment(i64),
}

#[derive(Debug)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<usize>,
    until: Option<Until>,
    week_start: Weekday,
    /// With the ordinal, such as the last Friday.
    days: Vec<(i16, Weekday)>,
    month_days: Vec<i8>,
    months: Vec<i8>,
    positions: Vec<i16>,
}

fn weekday(name: &str) -> Option<Weekday> {
    Some(match name {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

/// `20270701`
fn compact_date(text: &str) -> Option<Date> {
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |range: std::ops::Range<usize>| text[range].parse::<i16>().ok();
    let (year, month, day) = (part(0..4)?, part(4..6)?, part(6..8)?);
    Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()
}

/// `20270701`, `20270701T100000` or `20270701T100000Z`
fn stamp(text: &str) -> Option<Until> {
    let Some((date, time)) = text.split_once('T') else {
        return compact_date(text).map(Until::Day);
    };
    let date = compact_date(date)?;
    let (time, utc) = match time.strip_suffix('Z') {
        Some(time) => (time, true),
        None => (time, false),
    };
    if time.len() != 6 || !time.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |at: usize| time[at..at + 2].parse::<i8>().ok();
    let (hour, minute, second) = (part(0)?, part(2)?, part(4)?.min(59));
    if hour > 23 || minute > 59 {
        return None;
    }
    let local = date.at(hour, minute, second, 0);
    if !utc {
        return Some(Until::Local(local));
    }
    let moment = local.to_zoned(TimeZone::UTC).ok()?.timestamp();
    Some(Until::Moment(moment.as_millisecond()))
}

fn numbers<T: std::str::FromStr>(list: &str) -> Option<Vec<T>> {
    list.split(',').map(|text| text.parse().ok()).collect()
}

fn rule(text: &str) -> Option<Rule> {
    let mut freq = None;
    let mut rule = Rule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until: None,
        week_start: Weekday::Monday,
        days: vec![],
        month_days: vec![],
        months: vec![],
        positions: vec![],
    };
    for part in text.split(';').filter(|part| !part.is_empty()) {
        let (name, value) = part.split_once('=')?;
        match name.to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match value {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                });
            }
            "INTERVAL" => {
                rule.interval = value
                    .parse::<i64>()
                    .ok()
                    .filter(|n| (1..=1000).contains(n))?
            }
            "COUNT" => rule.count = Some(value.parse().ok()?),
            "UNTIL" => rule.until = Some(stamp(value)?),
            "WKST" => rule.week_start = weekday(value)?,
            "BYDAY" => {
                for day in value.split(',') {
                    let at = day.len().checked_sub(2)?;
                    let (number, name) = (day.get(..at)?, day.get(at..)?);
                    let number = match number {
                        "" => 0,
                        number => number.parse::<i16>().ok().filter(|n| *n != 0)?,
                    };
                    rule.days.push((number, weekday(name)?));
                }
            }
            "BYMONTHDAY" => rule.month_days = numbers(value)?,
            "BYMONTH" => rule.months = numbers(value)?,
            "BYSETPOS" => rule.positions = numbers(value)?,
            _ => return None,
        }
    }
    rule.freq = freq?;
    Some(rule)
}

fn plus_days(date: Date, days: i64) -> Option<Date> {
    date.checked_add(Span::new().try_days(days).ok()?).ok()
}

/// The first day of the month that is this many months later.
fn plus_months(date: Date, months: i64) -> Option<Date> {
    let total = i64::from(date.year()) * 12 + i64::from(date.month()) - 1 + months;
    let year = i16::try_from(total.div_euclid(12)).ok()?;
    let month = i8::try_from(total.rem_euclid(12) + 1).ok()?;
    Date::new(year, month, 1).ok()
}

/// Every day from `first` on, for this many days.
fn span(first: Date, days: i64) -> impl Iterator<Item = Date> {
    (0..days).filter_map(move |n| plus_days(first, n))
}

/// The day's number among its weekdays, from the front and from the back.
fn ordinal(date: Date, first: Date, days: i64) -> (i16, i16) {
    let at = first
        .until(date)
        .map_or(0, |span| i64::from(span.get_days()));
    let front = at / 7 + 1;
    let back = -((days - 1 - at) / 7 + 1);
    (
        i16::try_from(front).unwrap_or(0),
        i16::try_from(back).unwrap_or(0),
    )
}

impl Rule {
    fn in_months(&self, date: Date) -> bool {
        self.months.is_empty() || self.months.contains(&date.month())
    }

    fn in_month_days(&self, date: Date) -> bool {
        let back = date.day() - date.days_in_month() - 1;
        self.month_days.is_empty()
            || self.month_days.contains(&date.day())
            || self.month_days.contains(&back)
    }

    /// `first` and `days` are the month or year that an ordinal counts in.
    fn in_days(&self, date: Date, first: Date, days: i64) -> bool {
        let (front, back) = ordinal(date, first, days);
        self.days.is_empty()
            || self
                .days
                .iter()
                .any(|(number, day)| *day == date.weekday() && [0, front, back].contains(number))
    }

    /// The days of one month that the rule names, or the day of the start.
    fn of_month(&self, first: Date, start: Date) -> Vec<Date> {
        let days = i64::from(first.days_in_month());
        if self.month_days.is_empty() && self.days.is_empty() {
            return span(first, days)
                .filter(|date| date.day() == start.day())
                .collect();
        }
        span(first, days)
            .filter(|date| self.in_month_days(*date) && self.in_days(*date, first, days))
            .collect()
    }

    /// The days of the nth period, in order. `None` once dates end.
    fn period(&self, start: Date, n: i64) -> Option<Vec<Date>> {
        let step = n.checked_mul(self.interval)?;
        let days = match self.freq {
            Freq::Daily => {
                let date = plus_days(start, step)?;
                let first = date.first_of_month();
                let days = i64::from(date.days_in_month());
                let fits = self.in_months(date)
                    && self.in_month_days(date)
                    && self.in_days(date, first, days);
                if fits { vec![date] } else { vec![] }
            }
            Freq::Weekly => {
                let back = i64::from(self.week_start.until(start.weekday()));
                let first = plus_days(start, step.checked_mul(7)? - back)?;
                span(first, 7)
                    .filter(|date| self.in_months(*date))
                    .filter(|date| match self.days.is_empty() {
                        true => date.weekday() == start.weekday(),
                        false => self.days.iter().any(|(_, day)| *day == date.weekday()),
                    })
                    .collect()
            }
            Freq::Monthly => {
                let first = plus_months(start, step)?;
                if self.in_months(first) {
                    self.of_month(first, start)
                } else {
                    vec![]
                }
            }
            Freq::Yearly => {
                let year = i16::try_from(i64::from(start.year()) + step).ok()?;
                let first = Date::new(year, 1, 1).ok()?;
                if self.months.is_empty() && self.month_days.is_empty() {
                    if self.days.is_empty() {
                        // The 29th of February comes only in leap years.
                        Date::new(year, start.month(), start.day())
                            .into_iter()
                            .collect()
                    } else {
                        let days = i64::from(first.days_in_year());
                        span(first, days)
                            .filter(|date| self.in_days(*date, first, days))
                            .collect()
                    }
                } else {
                    (0..12)
                        .filter_map(|month| plus_months(first, month))
                        .filter(|first| self.in_months(*first))
                        .flat_map(|first| self.of_month(first, start))
                        .collect()
                }
            }
        };
        if self.positions.is_empty() {
            return Some(days);
        }
        let count = i16::try_from(days.len()).unwrap_or(i16::MAX);
        Some(
            days.iter()
                .zip(1..)
                .filter(|(_, at)| {
                    self.positions.contains(at) || self.positions.contains(&(at - count - 1))
                })
                .map(|(date, _)| *date)
                .collect(),
        )
    }
}

/// The start of a series and how long each time is.
struct Series<'a> {
    first: DateTime,
    /// `None` for whole days.
    zone: Option<(&'a str, TimeZone)>,
    calendar: TimeZone,
    /// Milliseconds, or days.
    length: i64,
}

impl Series<'_> {
    fn new<'a>(start: &'a When, end: &When, calendar_zone: &str) -> Option<Series<'a>> {
        let calendar = zone(calendar_zone);
        match (start, end) {
            (When::Day { date }, When::Day { date: end }) => {
                let first: Date = date.parse().ok()?;
                let end: Date = end.parse().ok()?;
                Some(Series {
                    first: first.at(0, 0, 0, 0),
                    zone: None,
                    calendar,
                    length: i64::from(first.until(end).ok()?.get_days()).max(1),
                })
            }
            (When::Time { at, zone: name }, When::Time { at: end, .. }) => {
                let tz = zone(name);
                let first = Timestamp::from_millisecond(*at).ok()?;
                Some(Series {
                    first: tz.to_datetime(first),
                    zone: Some((name.as_str(), tz)),
                    calendar,
                    length: (end - at).max(0),
                })
            }
            _ => None,
        }
    }

    /// The time that begins at this local date and hour. An hour that a clock
    /// change skips moves on by the change, and one that comes twice is the
    /// first of them, as RFC 5545 says.
    fn time(&self, local: DateTime) -> Option<Time> {
        match &self.zone {
            Some((name, tz)) => {
                let at = tz.to_zoned(local).ok()?.timestamp().as_millisecond();
                self.moment(name, at)
            }
            None => {
                let (first, last) = (local.date(), plus_days(local.date(), self.length)?);
                let day = |date: Date| When::Day {
                    date: date.to_string(),
                };
                Some(Time {
                    start: day(first),
                    end: day(last),
                    starts_at: midnight(first, &self.calendar)?,
                    ends_at: midnight(last, &self.calendar)?,
                })
            }
        }
    }

    fn moment(&self, name: &str, at: i64) -> Option<Time> {
        let end = at.checked_add(self.length)?;
        let time = |at| When::Time {
            at,
            zone: name.to_owned(),
        };
        Some(Time {
            start: time(at),
            end: time(end),
            starts_at: at,
            ends_at: end,
        })
    }

    /// The moments that an RDATE or EXDATE line names.
    fn listed(&self, line: &str, values: &str) -> Option<Vec<i64>> {
        // `RDATE;VALUE=PERIOD` has another form, and is refused here.
        let zone = line
            .split(';')
            .find_map(|part| part.strip_prefix("TZID="))
            .map(zone);
        values
            .split(',')
            .map(|value| {
                Some(match (stamp(value)?, &self.zone) {
                    (Until::Moment(at), _) => at,
                    (Until::Day(date), None) => midnight(date, &self.calendar)?,
                    // Without a time it means the usual one.
                    (Until::Day(date), Some(_)) => {
                        self.time(date.to_datetime(self.first.time()))?.starts_at
                    }
                    (Until::Local(local), None) => midnight(local.date(), &self.calendar)?,
                    (Until::Local(local), Some((_, own))) => {
                        let zone = zone.as_ref().unwrap_or(own);
                        zone.to_zoned(local).ok()?.timestamp().as_millisecond()
                    }
                })
            })
            .collect()
    }

    /// Whether the rule has ended before this time.
    fn over(&self, until: Until, local: DateTime, time: &Time) -> bool {
        match until {
            Until::Day(last) => local.date() > last,
            Until::Local(last) => local > last,
            // For whole days Google may still write a moment.
            Until::Moment(last) if self.zone.is_none() => local
                .to_zoned(TimeZone::UTC)
                .map_or(true, |utc| utc.timestamp().as_millisecond() > last),
            Until::Moment(last) => time.starts_at > last,
        }
    }

    /// Hands every time of the rule to `take`, in order, until that is false.
    fn follow(&self, rule: &Rule, take: &mut dyn FnMut(Time) -> bool) {
        let (start, clock) = (self.first.date(), self.first.time());
        let mut count = 0;
        for n in 0..MAX_PERIODS {
            let Some(days) = rule.period(start, n) else {
                return;
            };
            for date in days.into_iter().filter(|date| *date >= start) {
                let local = date.to_datetime(clock);
                let Some(time) = self.time(local) else { return };
                if rule
                    .until
                    .is_some_and(|until| self.over(until, local, &time))
                {
                    return;
                }
                if rule.count.is_some_and(|max| count >= max) {
                    return;
                }
                count += 1;
                if !take(time) {
                    return;
                }
            }
        }
    }
}

/// The times of a series that touch `from..to`, at most `max` of them.
pub(super) fn times(
    start: &When,
    end: &When,
    lines: &[String],
    calendar_zone: &str,
    (from, to): (i64, i64),
    max: usize,
) -> Times {
    let mut found = Times::default();
    let Some(series) = Series::new(start, end, calendar_zone) else {
        found.unknown = true;
        return found;
    };
    let mut without = Vec::new();
    let mut all = Vec::new();
    let mut ruled = false;
    let touches =
        |time: &Time| time.starts_at < to && (time.ends_at > from || time.starts_at >= from);
    for line in lines {
        let Some((head, values)) = line.split_once(':') else {
            found.unknown = true;
            continue;
        };
        match head.split(';').next().unwrap_or_default() {
            "RRULE" => match rule(values) {
                Some(rule) => {
                    ruled = true;
                    series.follow(&rule, &mut |time| {
                        let goes_on = time.starts_at < to && all.len() < max;
                        if touches(&time) {
                            all.push(time);
                        }
                        goes_on
                    });
                }
                None => found.unknown = true,
            },
            "EXDATE" => match series.listed(head, values) {
                Some(moments) => without.extend(moments),
                None => found.unknown = true,
            },
            "RDATE" => match series.listed(head, values) {
                Some(moments) => {
                    let times = moments.into_iter().filter_map(|at| match &series.zone {
                        Some((name, _)) => series.moment(name, at),
                        None => {
                            let day = Timestamp::from_millisecond(at).ok()?;
                            series.time(series.calendar.to_datetime(day))
                        }
                    });
                    all.extend(times.filter(touches));
                }
                None => found.unknown = true,
            },
            _ => found.unknown = true,
        }
    }
    // The first time counts, also if no rule names it or none is understood.
    let first = instant(start, &series.calendar);
    if !ruled || !all.iter().any(|time| Some(time.starts_at) == first) {
        all.extend(series.time(series.first).filter(touches));
    }
    all.retain(|time| !without.contains(&time.starts_at));
    all.sort_by_key(|time| time.starts_at);
    all.dedup_by_key(|time| time.starts_at);
    all.truncate(max);
    found.times = all;
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_millisecond()
    }

    /// Local starts from 2026 to 2032, in Los Angeles, for an hour each.
    fn starts(first: &str, lines: &[&str]) -> Vec<String> {
        let name = "America/Los_Angeles";
        let local: DateTime = first.parse().unwrap();
        let begin = local.in_tz(name).unwrap().timestamp().as_millisecond();
        let time = |at| When::Time {
            at,
            zone: name.into(),
        };
        let lines: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
        let range = (at("2026-01-01T00:00:00Z"), at("2032-01-01T00:00:00Z"));
        let found = times(
            &time(begin),
            &time(begin + 3_600_000),
            &lines,
            "UTC",
            range,
            500,
        );
        assert!(!found.unknown, "{lines:?}");
        found
            .times
            .iter()
            .map(|time| {
                let start = Timestamp::from_millisecond(time.starts_at).unwrap();
                let local = zone(name).to_datetime(start);
                local.strftime("%Y-%m-%d %H:%M").to_string()
            })
            .collect()
    }

    fn dates(first: &str, lines: &[&str]) -> Vec<String> {
        let cut = |start: String| start[..10].to_owned();
        starts(first, lines).into_iter().map(cut).collect()
    }

    /// From the examples in RFC 5545, section 3.8.5.3, moved to later years.
    #[test]
    fn rules_of_the_standard() {
        let daily = dates(
            "2026-09-02T09:00",
            &["RRULE:FREQ=DAILY;INTERVAL=10;COUNT=3"],
        );
        assert_eq!(daily, ["2026-09-02", "2026-09-12", "2026-09-22"]);
        let weekly = "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=5;WKST=SU;BYDAY=TU,TH";
        assert_eq!(
            dates("2026-09-01T09:00", &[weekly]),
            [
                "2026-09-01",
                "2026-09-03",
                "2026-09-15",
                "2026-09-17",
                "2026-09-29"
            ]
        );
        let first_friday = "RRULE:FREQ=MONTHLY;COUNT=3;BYDAY=1FR";
        assert_eq!(
            dates("2026-09-04T09:00", &[first_friday]),
            ["2026-09-04", "2026-10-02", "2026-11-06"]
        );
        let last_monday = "RRULE:FREQ=MONTHLY;COUNT=3;BYDAY=-1MO";
        assert_eq!(
            dates("2026-09-28T09:00", &[last_monday]),
            ["2026-09-28", "2026-10-26", "2026-11-30"]
        );
        let last_day = "RRULE:FREQ=MONTHLY;COUNT=3;BYMONTHDAY=-1";
        assert_eq!(
            dates("2026-12-31T09:00", &[last_day]),
            ["2026-12-31", "2027-01-31", "2027-02-28"]
        );
        let last_workday = "RRULE:FREQ=MONTHLY;COUNT=3;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1";
        assert_eq!(
            dates("2026-09-30T09:00", &[last_workday]),
            ["2026-09-30", "2026-10-30", "2026-11-30"]
        );
        let thanksgiving = "RRULE:FREQ=YEARLY;COUNT=3;BYMONTH=11;BYDAY=4TH";
        assert_eq!(
            dates("2026-11-26T09:00", &[thanksgiving]),
            ["2026-11-26", "2027-11-25", "2028-11-23"]
        );
        let monday_20 = "RRULE:FREQ=YEARLY;COUNT=2;BYDAY=20MO";
        assert_eq!(
            dates("2026-05-18T09:00", &[monday_20]),
            ["2026-05-18", "2027-05-17"]
        );
    }

    /// The same rule gives other days if the week starts on another day.
    #[test]
    fn the_start_of_the_week_matters() {
        let rule =
            |day: &str| format!("RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST={day}");
        assert_eq!(
            dates("2027-08-03T09:00", &[&rule("MO")]),
            ["2027-08-03", "2027-08-08", "2027-08-17", "2027-08-22"]
        );
        assert_eq!(
            dates("2027-08-03T09:00", &[&rule("SU")]),
            ["2027-08-03", "2027-08-15", "2027-08-17", "2027-08-29"]
        );
    }

    #[test]
    fn days_that_a_month_or_year_lacks_are_left_out() {
        assert_eq!(
            dates("2027-01-31T09:00", &["RRULE:FREQ=MONTHLY;COUNT=3"]),
            ["2027-01-31", "2027-03-31", "2027-05-31"]
        );
        assert_eq!(
            dates("2028-02-29T09:00", &["RRULE:FREQ=YEARLY;UNTIL=20320301"]),
            ["2028-02-29"]
        );
    }

    #[test]
    fn local_time_stays_through_a_clock_change() {
        // Clocks go forward on 14 March 2027 at 2:00.
        let rule = "RRULE:FREQ=DAILY;COUNT=3";
        assert_eq!(
            starts("2027-03-13T09:00", &[rule]),
            ["2027-03-13 09:00", "2027-03-14 09:00", "2027-03-15 09:00"]
        );
        // 2:30 doesn't exist that day.
        assert_eq!(
            starts("2027-03-13T02:30", &[rule]),
            ["2027-03-13 02:30", "2027-03-14 03:30", "2027-03-15 02:30"]
        );
    }

    #[test]
    fn an_end_counts_with_its_last_moment() {
        let days = |until: &str| {
            let rule = format!("RRULE:FREQ=DAILY;UNTIL={until}");
            dates("2027-07-01T10:00", &[&rule]).len()
        };
        // 10:00 in Los Angeles is 17:00 in UTC.
        assert_eq!(days("20270703T170000Z"), 3);
        assert_eq!(days("20270703T165959Z"), 2);
        assert_eq!(days("20270703"), 3);
        assert_eq!(days("20270703T095959"), 2);
    }

    #[test]
    fn single_times_are_added_and_left_out() {
        let lines = [
            "RRULE:FREQ=WEEKLY;COUNT=4",
            "EXDATE;TZID=America/Los_Angeles:20270708T100000,20270715T100000",
            "RDATE:20270703T170000Z",
        ];
        assert_eq!(
            dates("2027-07-01T10:00", &lines),
            ["2027-07-01", "2027-07-03", "2027-07-22"]
        );
    }

    #[test]
    fn whole_days_stay_whole() {
        let day = |date: &str| When::Day { date: date.into() };
        let lines = [
            "RRULE:FREQ=WEEKLY;UNTIL=20270722".to_owned(),
            "EXDATE;VALUE=DATE:20270708".to_owned(),
        ];
        let range = (at("2027-07-01T00:00:00Z"), at("2027-08-01T00:00:00Z"));
        let found = times(
            &day("2027-07-01"),
            &day("2027-07-03"),
            &lines,
            "Europe/Berlin",
            range,
            500,
        );
        let starts: Vec<_> = found.times.iter().map(|time| &time.start).collect();
        assert_eq!(
            starts,
            [&day("2027-07-01"), &day("2027-07-15"), &day("2027-07-22")]
        );
        assert_eq!(found.times[1].end, day("2027-07-17"));
    }

    #[test]
    fn an_unknown_rule_says_so_and_shows_the_first_time() {
        let time = |at| When::Time {
            at,
            zone: "UTC".into(),
        };
        let start = at("2027-07-01T10:00:00Z");
        let range = (start - 1, start + 1_000_000_000);
        for line in [
            "RRULE:FREQ=SECONDLY",
            "RRULE:FREQ=DAILY;BYHOUR=9,17",
            "RRULE:COUNT=2",
            "EXRULE:FREQ=DAILY",
            "junk",
        ] {
            let lines = [line.to_owned()];
            let found = times(&time(start), &time(start + 1), &lines, "UTC", range, 500);
            assert!(found.unknown, "{line}");
            assert_eq!(found.times.len(), 1, "{line}");
        }
    }

    #[test]
    fn only_the_asked_range_and_number_come_back() {
        let time = |at| When::Time {
            at,
            zone: "UTC".into(),
        };
        let lines = ["RRULE:FREQ=DAILY".to_owned()];
        let start = at("2010-01-01T23:30:00Z");
        let range = (at("2027-07-02T00:00:00Z"), at("2027-07-04T00:00:00Z"));
        let hour = 3_600_000;
        let found = times(&time(start), &time(start + hour), &lines, "UTC", range, 500);
        // The one that began the evening before still runs.
        let starts: Vec<_> = found.times.iter().map(|time| time.starts_at).collect();
        assert_eq!(
            starts,
            [
                at("2027-07-01T23:30:00Z"),
                at("2027-07-02T23:30:00Z"),
                at("2027-07-03T23:30:00Z"),
            ]
        );
        let found = times(&time(start), &time(start + hour), &lines, "UTC", range, 2);
        assert_eq!(found.times.len(), 2);
    }
}
