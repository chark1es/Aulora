//! When a series happens: RRULE, RDATE and EXDATE of RFC 5545, as far as
//! calendars use them. A rule with a part that isn't known here is reported, so
//! that nobody takes the times that are missing for free ones.
//!
//! Others write these rules, also into calendars that they only share. So nothing here grows
//! with what a rule says: a time is a number until somebody needs it, and [`Work`] ends.
use super::{
    DAY_MS,
    wire::{midnight, zone},
};
use aulora_api::calendar::When;
use jiff::{
    Span, Timestamp,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};

pub(super) mod rewrite;

/// A daily event reaches a hundred years with it.
const MAX_PERIODS: i64 = 40_000;
/// More than any rule needs that people make.
const MAX_LIST: usize = 100;

/// How many days one request may still look at, for all its series together. A rule that
/// begins long ago and counts, or that never fits, is cheap to write and slow to follow.
#[derive(Clone, Copy, Debug)]
pub(super) struct Work(u64);

impl Work {
    pub fn new(days: u64) -> Self {
        Self(days)
    }

    /// Nothing is left, so times can be missing.
    pub fn is_spent(self) -> bool {
        self.0 == 0
    }

    fn take(&mut self, days: u64) -> bool {
        self.0 = self.0.saturating_sub(days);
        !self.is_spent()
    }
}

#[derive(Debug, Default)]
pub(super) struct Times {
    /// When each of them starts. In order, without a double.
    pub starts: Vec<i64>,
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
    let some = list.split(',').take(MAX_LIST + 1);
    let all: Vec<T> = some.map(|text| text.parse().ok()).collect::<Option<_>>()?;
    (all.len() <= MAX_LIST).then_some(all)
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
                    if rule.days.len() > MAX_LIST {
                        return None;
                    }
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

fn days_between(from: Date, to: Date) -> i64 {
    from.until(to).map_or(0, |span| i64::from(span.get_days()))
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

    /// The first day of the nth period. `None` once dates end.
    fn begins(&self, start: Date, n: i64) -> Option<Date> {
        let step = n.checked_mul(self.interval)?;
        match self.freq {
            Freq::Daily => plus_days(start, step),
            Freq::Weekly => {
                let back = i64::from(self.week_start.until(start.weekday()));
                plus_days(start, step.checked_mul(7)? - back)
            }
            Freq::Monthly => plus_months(start, step),
            Freq::Yearly => {
                let year = i16::try_from(i64::from(start.year()) + step).ok()?;
                Date::new(year, 1, 1).ok()
            }
        }
    }

    /// How many periods surely are over before this day. A rule that counts needs all of them.
    fn over_before(&self, start: Date, day: Date) -> i64 {
        if self.count.is_some() || day <= start {
            return 0;
        }
        let months = |date: Date| i64::from(date.year()) * 12 + i64::from(date.month());
        let units = match self.freq {
            Freq::Daily => days_between(start, day),
            Freq::Weekly => days_between(start, day) / 7,
            Freq::Monthly => months(day) - months(start),
            Freq::Yearly => i64::from(day.year() - start.year()),
        };
        (units / self.interval - 1).max(0)
    }

    /// How many days [`Self::period`] looks at.
    fn cost(&self) -> u64 {
        match self.freq {
            Freq::Daily => 1,
            Freq::Weekly => 7,
            Freq::Monthly => 31,
            Freq::Yearly => {
                let is_plain =
                    self.months.is_empty() && self.month_days.is_empty() && self.days.is_empty();
                if is_plain { 1 } else { 366 }
            }
        }
    }

    /// The days of the period that begins with `first`, in order.
    fn period(&self, start: Date, first: Date) -> Vec<Date> {
        let days = match self.freq {
            Freq::Daily => {
                let date = first;
                let first = date.first_of_month();
                let days = i64::from(date.days_in_month());
                let fits = self.in_months(date)
                    && self.in_month_days(date)
                    && self.in_days(date, first, days);
                if fits { vec![date] } else { vec![] }
            }
            Freq::Weekly => span(first, 7)
                .filter(|date| self.in_months(*date))
                .filter(|date| match self.days.is_empty() {
                    true => date.weekday() == start.weekday(),
                    false => self.days.iter().any(|(_, day)| *day == date.weekday()),
                })
                .collect(),
            Freq::Monthly => {
                if self.in_months(first) {
                    self.of_month(first, start)
                } else {
                    vec![]
                }
            }
            Freq::Yearly => {
                if self.months.is_empty() && self.month_days.is_empty() {
                    if self.days.is_empty() {
                        // The 29th of February comes only in leap years.
                        Date::new(first.year(), start.month(), start.day())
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
            return days;
        }
        let count = i16::try_from(days.len()).unwrap_or(i16::MAX);
        days.iter()
            .zip(1..)
            .filter(|(_, at)| {
                self.positions.contains(at) || self.positions.contains(&(at - count - 1))
            })
            .map(|(date, _)| *date)
            .collect()
    }
}

/// The start of a series and how long each time is.
pub(super) struct Series<'a> {
    first: DateTime,
    /// The moment itself, unless it is a whole day. In the hour that comes twice, the clock alone
    /// doesn't say which of the two it is.
    begins: Option<i64>,
    /// `None` for whole days.
    zone: Option<(&'a str, TimeZone)>,
    calendar: TimeZone,
    /// Milliseconds, or days.
    length: i64,
}

impl<'a> Series<'a> {
    pub fn new(start: &'a When, end: &When, calendar_zone: &str) -> Option<Self> {
        let calendar = zone(calendar_zone);
        match (start, end) {
            (When::Day { date }, When::Day { date: end }) => {
                let first: Date = date.parse().ok()?;
                let end: Date = end.parse().ok()?;
                Some(Series {
                    first: first.at(0, 0, 0, 0),
                    begins: None,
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
                    begins: Some(*at),
                    zone: Some((name.as_str(), tz)),
                    calendar,
                    length: (end - at).max(0),
                })
            }
            _ => None,
        }
    }

    /// The day on which this moment is here, or on which it would be.
    fn day(&self, at: i64) -> Option<Date> {
        let zone = self.zone.as_ref().map_or(&self.calendar, |(_, tz)| tz);
        let at = Timestamp::from_millisecond(at).ok()?;
        Some(zone.to_datetime(at).date())
    }

    /// The time that begins at this local date and hour. An hour that a clock
    /// change skips moves on by the change, and one that comes twice is the
    /// first of them, as RFC 5545 says. Only the start of the series says itself which one it is.
    fn at(&self, local: DateTime) -> Option<i64> {
        if self.begins.is_some() && local == self.first {
            return self.begins;
        }
        match &self.zone {
            Some((_, tz)) => Some(tz.to_zoned(local).ok()?.timestamp().as_millisecond()),
            None => midnight(local.date(), &self.calendar),
        }
    }

    /// The time that an RDATE names. A whole day begins at midnight, whatever it says.
    fn settled(&self, at: i64) -> Option<i64> {
        match &self.zone {
            Some(_) => Some(at),
            None => midnight(self.day(at)?, &self.calendar),
        }
    }

    fn ends_at(&self, at: i64) -> Option<i64> {
        match &self.zone {
            Some(_) => at.checked_add(self.length),
            None => midnight(plus_days(self.day(at)?, self.length)?, &self.calendar),
        }
    }

    /// The start and the end of the time that starts at this moment, in words.
    pub fn time(&self, at: i64) -> Option<(When, When)> {
        match &self.zone {
            Some((name, _)) => {
                let time = |at| When::Time {
                    at,
                    zone: (*name).to_owned(),
                };
                Some((time(at), time(at.checked_add(self.length)?)))
            }
            None => {
                let first = self.day(at)?;
                let day = |date: Date| When::Day {
                    date: date.to_string(),
                };
                Some((day(first), day(plus_days(first, self.length)?)))
            }
        }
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
                    (Until::Day(date), Some(_)) => self.at(date.to_datetime(self.first.time()))?,
                    (Until::Local(local), None) => midnight(local.date(), &self.calendar)?,
                    (Until::Local(local), Some((_, own))) => match &zone {
                        Some(zone) if zone != own => {
                            zone.to_zoned(local).ok()?.timestamp().as_millisecond()
                        }
                        _ => self.at(local)?,
                    },
                })
            })
            .collect()
    }

    /// Whether the rule has ended before this time.
    fn over(&self, until: Until, local: DateTime, at: i64) -> bool {
        match until {
            Until::Day(last) => local.date() > last,
            Until::Local(last) => local > last,
            // For whole days Google may still write a moment.
            Until::Moment(last) if self.zone.is_none() => local
                .to_zoned(TimeZone::UTC)
                .map_or(true, |utc| utc.timestamp().as_millisecond() > last),
            Until::Moment(last) => at > last,
        }
    }

    /// The days on which a time can begin that touches the range, and some around them.
    fn around(&self, (from, to): (i64, i64)) -> (Date, Date) {
        let length = match &self.zone {
            Some(_) => self.length / DAY_MS + 1,
            None => self.length,
        };
        let first = self.day(from).and_then(|day| plus_days(day, -length - 2));
        let last = self.day(to).and_then(|day| plus_days(day, 2));
        (first.unwrap_or(Date::MIN), last.unwrap_or(Date::MAX))
    }

    /// Hands the times of the rule that can touch the range to `take`, in order, until that
    /// is false.
    fn follow(
        &self,
        rule: &Rule,
        range: (i64, i64),
        work: &mut Work,
        take: &mut dyn FnMut(i64) -> bool,
    ) {
        let (start, clock) = (self.first.date(), self.first.time());
        let (early, late) = self.around(range);
        let skipped = rule.over_before(start, early);
        let mut count = 0;
        for n in skipped..skipped.saturating_add(MAX_PERIODS) {
            let Some(first) = rule.begins(start, n) else {
                return;
            };
            if first > late || !work.take(rule.cost()) {
                return;
            }
            let days = rule.period(start, first);
            for date in days.into_iter().filter(|date| *date >= start) {
                if date > late || rule.count.is_some_and(|max| count >= max) {
                    return;
                }
                count += 1;
                // An end before the range shows with the first day that isn't.
                if date < early {
                    continue;
                }
                let local = date.to_datetime(clock);
                let Some(at) = self.at(local) else { return };
                let is_over = rule.until.is_some_and(|until| self.over(until, local, at));
                if is_over || !work.take(1) || !take(at) {
                    return;
                }
            }
        }
    }
}

/// Keeps the first ones.
fn tidy(all: &mut Vec<i64>, max: usize) {
    all.sort_unstable();
    all.dedup();
    all.truncate(max);
}

/// The first `max` times of a series that touch the range, without these.
pub(super) fn times(
    series: &Series<'_>,
    lines: &[String],
    without: &[i64],
    (from, to): (i64, i64),
    max: usize,
    work: &mut Work,
) -> Times {
    let mut found = Times::default();
    let mut without = without.to_vec();
    for line in lines {
        if let Some((head, values)) = line.split_once(':')
            && head.split(';').next() == Some("EXDATE")
        {
            match series.listed(head, values) {
                Some(moments) => without.extend(moments),
                None => found.unknown = true,
            }
        }
    }
    without.sort_unstable();
    let fits = |at: i64| {
        let touches = at < to && (at >= from || series.ends_at(at).is_some_and(|end| end > from));
        touches && without.binary_search(&at).is_err()
    };
    let mut all = Vec::new();
    for line in lines {
        let Some((head, values)) = line.split_once(':') else {
            found.unknown = true;
            continue;
        };
        match head.split(';').next().unwrap_or_default() {
            "RRULE" => match rule(values) {
                Some(rule) => {
                    let mut own = 0;
                    series.follow(&rule, (from, to), work, &mut |at| {
                        if fits(at) {
                            all.push(at);
                            own += 1;
                        }
                        at < to && own < max
                    });
                }
                None => found.unknown = true,
            },
            "RDATE" => match series.listed(head, values) {
                Some(moments) => {
                    let times = moments.into_iter().filter_map(|at| series.settled(at));
                    all.extend(times.filter(|at| fits(*at)));
                }
                None => found.unknown = true,
            },
            "EXDATE" => {}
            _ => found.unknown = true,
        }
        tidy(&mut all, max);
    }
    // The first time counts, also if no rule names it or none is understood.
    all.extend(series.at(series.first).filter(|at| fits(*at)));
    tidy(&mut all, max);
    found.starts = all;
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_millisecond()
    }

    fn time(at: i64) -> When {
        When::Time {
            at,
            zone: "UTC".into(),
        }
    }

    /// With enough work for all of them.
    fn found(
        (start, end): (&When, &When),
        lines: &[String],
        zone: &str,
        range: (i64, i64),
        max: usize,
    ) -> Times {
        let series = Series::new(start, end, zone).unwrap();
        let mut work = Work::new(1_000_000);
        let found = times(&series, lines, &[], range, max, &mut work);
        assert!(!work.is_spent());
        found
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
        let both = (&time(begin), &time(begin + 3_600_000));
        let found = found(both, &lines, "UTC", range, 500);
        assert!(!found.unknown, "{lines:?}");
        found
            .starts
            .iter()
            .map(|at| {
                let start = Timestamp::from_millisecond(*at).unwrap();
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

    /// Clocks go back in Berlin on 31 October 2027, so 2:30 comes twice. This is the second one.
    #[test]
    fn a_series_begins_at_its_own_moment_in_the_hour_that_comes_twice() {
        let berlin = |at| When::Time {
            at,
            zone: "Europe/Berlin".into(),
        };
        let (begins, hour) = (at("2027-10-31T02:30:00+01:00"), 3_600_000);
        let both = (&berlin(begins), &berlin(begins + hour));
        let range = (at("2027-10-01T00:00:00Z"), at("2027-11-15T00:00:00Z"));
        let next = [
            at("2027-11-07T02:30:00+01:00"),
            at("2027-11-14T02:30:00+01:00"),
        ];
        let look = |lines: &[&str]| {
            let lines: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
            found(both, &lines, "UTC", range, 500).starts
        };
        let all = look(&["RRULE:FREQ=WEEKLY"]);
        assert_eq!(all, [begins, next[0], next[1]]);
        assert_eq!(look(&["RRULE:FREQ=WEEKLY;COUNT=2"]), [begins, next[0]]);
        // The first time is there without a rule, too, and can be left out by its clock.
        assert_eq!(look(&[]), [begins]);
        let gone = "EXDATE;TZID=Europe/Berlin:20271031T023000";
        assert_eq!(look(&["RRULE:FREQ=WEEKLY", gone]), next);

        // One that only comes by there takes the first of the two, as the standard says.
        let earlier = at("2027-10-24T02:30:00+02:00");
        let both = (&berlin(earlier), &berlin(earlier + hour));
        let lines = ["RRULE:FREQ=WEEKLY;COUNT=2".to_owned()];
        let found = found(both, &lines, "UTC", range, 500).starts;
        assert_eq!(found, [earlier, at("2027-10-31T02:30:00+02:00")]);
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
        let (start, end) = (day("2027-07-01"), day("2027-07-03"));
        let found = found((&start, &end), &lines, "Europe/Berlin", range, 500);
        let series = Series::new(&start, &end, "Europe/Berlin").unwrap();
        let times: Vec<_> = found.starts.iter().map(|at| series.time(*at)).collect();
        let both = |start, end| Some((day(start), day(end)));
        assert_eq!(
            times,
            [
                both("2027-07-01", "2027-07-03"),
                both("2027-07-15", "2027-07-17"),
                both("2027-07-22", "2027-07-24"),
            ]
        );
    }

    #[test]
    fn an_unknown_rule_says_so_and_shows_the_first_time() {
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
            let both = (&time(start), &time(start + 1));
            let found = found(both, &lines, "UTC", range, 500);
            assert!(found.unknown, "{line}");
            assert_eq!(found.starts, [start], "{line}");
        }
    }

    #[test]
    fn only_the_asked_range_and_number_come_back() {
        let lines = ["RRULE:FREQ=DAILY".to_owned()];
        let start = at("2010-01-01T23:30:00Z");
        let range = (at("2027-07-02T00:00:00Z"), at("2027-07-04T00:00:00Z"));
        let hour = 3_600_000;
        let both = (&time(start), &time(start + hour));
        // The one that began the evening before still runs.
        let starts = [
            at("2027-07-01T23:30:00Z"),
            at("2027-07-02T23:30:00Z"),
            at("2027-07-03T23:30:00Z"),
        ];
        assert_eq!(found(both, &lines, "UTC", range, 500).starts, starts);
        assert_eq!(found(both, &lines, "UTC", range, 2).starts, starts[..2]);
    }

    /// A range far from the start gives the same as following the rule from its beginning.
    #[test]
    fn what_is_skipped_changes_nothing() {
        let start = at("2024-01-31T22:00:00Z");
        let both = (&time(start), &time(start + 5 * 3_600_000));
        let all = (start, at("2031-01-01T00:00:00Z"));
        for rule in [
            "FREQ=DAILY;INTERVAL=3",
            "FREQ=DAILY;BYDAY=MO,FR",
            "FREQ=DAILY;UNTIL=20280615T220000Z",
            "FREQ=DAILY;COUNT=1300",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=MO",
            "FREQ=WEEKLY;INTERVAL=5",
            "FREQ=MONTHLY",
            "FREQ=MONTHLY;INTERVAL=5;BYDAY=-1FR",
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
            "FREQ=YEARLY;INTERVAL=2;BYMONTH=6;BYMONTHDAY=1,-1",
            "FREQ=YEARLY;BYDAY=20MO",
        ] {
            let lines = [format!("RRULE:{rule}")];
            let every = found(both, &lines, "UTC", all, 5000).starts;
            assert!(every.len() > 3, "{rule}");
            for week in 0..350 {
                let from = start + week * 7 * DAY_MS;
                let to = from + 30 * DAY_MS;
                let mut expected = every.clone();
                expected.retain(|at| *at < to && at + 5 * 3_600_000 > from);
                let some = found(both, &lines, "UTC", (from, to), 5000).starts;
                assert_eq!(some, expected, "{rule} in week {week}");
            }
        }
    }

    #[test]
    fn a_rule_can_take_only_so_much_work() {
        let start = at("1990-01-01T09:00:00Z");
        let (from, hour) = (at("2027-07-01T00:00:00Z"), 3_600_000);
        let both = (time(start), time(start + hour));
        let series = Series::new(&both.0, &both.1, "UTC").unwrap();
        let range = (from, from + 62 * DAY_MS);
        let look = |line: &str, days: u64| {
            let mut work = Work::new(days);
            let lines = [line.to_owned()];
            let found = times(&series, &lines, &[], range, 2001, &mut work);
            (found.starts.len(), work.is_spent())
        };
        // Its first 37 years cost nothing.
        assert_eq!(look("RRULE:FREQ=DAILY", 200), (62, false));
        // This one never comes, and ends with the range.
        let never = "RRULE:FREQ=MONTHLY;BYMONTH=2;BYMONTHDAY=30";
        assert_eq!(look(never, 400), (0, false));
        // One that counts has to be followed from its beginning, as far as there is work.
        let counted = "RRULE:FREQ=DAILY;COUNT=20000";
        assert_eq!(look(counted, 20_000), (62, false));
        assert_eq!(look(counted, 5_000), (0, true));
        // A list that nobody needs is refused.
        let long = format!("RRULE:FREQ=DAILY;BYDAY={}MO", "MO,".repeat(500));
        assert_eq!(look(&long, 200), (0, false));
    }

    #[test]
    fn many_dates_and_exceptions_leave_the_earliest() {
        let start = at("2027-07-01T10:00:00Z");
        let both = (time(start), time(start + 1));
        let series = Series::new(&both.0, &both.1, "UTC").unwrap();
        let day = |n: i64| {
            let at = Timestamp::from_millisecond(start + n * DAY_MS).unwrap();
            at.strftime("%Y%m%dT%H%M%SZ").to_string()
        };
        let list = |days: std::ops::Range<i64>| days.rev().map(day).collect::<Vec<_>>().join(",");
        let lines = [
            format!("RDATE:{}", list(0..60)),
            // Its first times are all left out, and that doesn't use up the limit.
            "RRULE:FREQ=DAILY".to_owned(),
            format!("EXDATE:{}", list(0..20)),
        ];
        let range = (start, start + 60 * DAY_MS);
        let mut work = Work::new(10_000);
        let changed = [start + 21 * DAY_MS];
        let found = times(&series, &lines, &changed, range, 5, &mut work);
        let days: Vec<_> = found
            .starts
            .iter()
            .map(|at| (at - start) / DAY_MS)
            .collect();
        assert_eq!(days, [20, 22, 23, 24, 25]);
    }
}
