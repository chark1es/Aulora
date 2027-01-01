//! Rewrites the lines of a series: cuts it in two, and moves it with its times. What isn't
//! understood completely is left alone, because the times of others would be wrong otherwise.
use super::{Freq, MAX_PERIODS, Rule, Series, Until, Work, rule};
use jiff::{
    Span, Timestamp,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};

/// Following a rule from its beginning takes no longer than this.
const WORK: u64 = 400_000;

/// Why a series can't be changed like this here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It has a rule that isn't understood, or more than one.
    Unknown,
    /// Its days follow a rule that would name others then.
    Days,
}

/// How far every time of a series moves on the clock, wherever that hangs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shift {
    days: i64,
    seconds: i64,
}

impl Shift {
    pub fn between(old: DateTime, new: DateTime) -> Option<Self> {
        let days = old.date().until(new.date()).ok()?.get_days();
        let clock = |at: DateTime| {
            let (hour, minute) = (i64::from(at.hour()), i64::from(at.minute()));
            hour * 3600 + minute * 60 + i64::from(at.second())
        };
        Some(Self {
            days: i64::from(days),
            seconds: clock(new) - clock(old),
        })
    }

    pub fn of(self, local: DateTime) -> Option<DateTime> {
        // One after the other: a span has one sign for all its units, so a day later and an
        // hour earlier would be a day and an hour earlier.
        let there = local.checked_add(Span::new().try_days(self.days).ok()?);
        let seconds = Span::new().try_seconds(self.seconds).ok()?;
        there.ok()?.checked_add(seconds).ok()
    }
}

/// `20270703T170000Z`
fn utc(at: i64) -> Option<String> {
    let at = Timestamp::from_millisecond(at).ok()?;
    Some(at.strftime("%Y%m%dT%H%M%SZ").to_string())
}

fn compact(date: Date) -> String {
    date.strftime("%Y%m%d").to_string()
}

fn short(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "MO",
        Weekday::Tuesday => "TU",
        Weekday::Wednesday => "WE",
        Weekday::Thursday => "TH",
        Weekday::Friday => "FR",
        Weekday::Saturday => "SA",
        Weekday::Sunday => "SU",
    }
}

/// The rule without these parts, and with one more.
fn without(text: &str, names: &[&str], more: Option<String>) -> String {
    let parts = text.split(';').filter(|part| {
        let name = part.split('=').next().unwrap_or_default();
        !part.is_empty() && !names.iter().any(|gone| name.eq_ignore_ascii_case(gone))
    });
    let parts: Vec<String> = parts.map(str::to_owned).chain(more).collect();
    parts.join(";")
}

/// The lines of a series, once all of them are understood.
struct Lines {
    /// As it is written, and what it means.
    rule: Option<(String, Rule)>,
    added: Vec<i64>,
    left_out: Vec<i64>,
}

impl Lines {
    fn read(series: &Series<'_>, lines: &[String]) -> Result<Self, Why> {
        let mut found = Self {
            rule: None,
            added: vec![],
            left_out: vec![],
        };
        for line in lines {
            let (head, values) = line.split_once(':').ok_or(Why::Unknown)?;
            let listed = || series.listed(head, values).ok_or(Why::Unknown);
            match head.split(';').next().unwrap_or_default() {
                "RRULE" if found.rule.is_none() => {
                    let rule = rule(values).ok_or(Why::Unknown)?;
                    found.rule = Some((values.to_owned(), rule));
                }
                "RDATE" => found.added.extend(listed()?),
                "EXDATE" => found.left_out.extend(listed()?),
                _ => return Err(Why::Unknown),
            }
        }
        Ok(found)
    }

    fn write(self, series: &Series<'_>) -> Option<Vec<String>> {
        let mut lines: Vec<String> = self
            .rule
            .map(|(text, _)| format!("RRULE:{text}"))
            .into_iter()
            .collect();
        for (name, mut moments) in [("RDATE", self.added), ("EXDATE", self.left_out)] {
            if moments.is_empty() {
                continue;
            }
            moments.sort_unstable();
            moments.dedup();
            let (head, values) = match series.zone {
                Some(_) => (name.to_owned(), moments.into_iter().map(utc).collect()),
                None => {
                    let day = |at| series.day(at).map(compact);
                    let days = moments.into_iter().map(day).collect::<Option<Vec<_>>>();
                    (format!("{name};VALUE=DATE"), days)
                }
            };
            lines.push(format!("{head}:{}", values?.join(",")));
        }
        Some(lines)
    }
}

/// The lines with more times that don't happen.
pub fn leaving_out(
    series: &Series<'_>,
    lines: &[String],
    cancelled: &[i64],
) -> Result<Vec<String>, Why> {
    let mut all = Lines::read(series, lines)?;
    all.left_out.extend(cancelled);
    all.write(series).ok_or(Why::Unknown)
}

/// Every line with the times of the series, which move like this. `to` is the series as it is
/// then. A moment stays what it is if nothing moves.
pub fn moved(
    series: &Series<'_>,
    lines: &[String],
    shift: Shift,
    to: &Series<'_>,
) -> Result<Vec<String>, Why> {
    let mut all = Lines::read(series, lines)?;
    if let Some((text, rule)) = &mut all.rule {
        if shift.days != 0 {
            let days = by_days(rule, series.first.date(), shift.days)?;
            if let Some(day) = days {
                *text = without(text, &["BYDAY"], Some(format!("BYDAY={}", short(day))));
            }
        }
        let until = rule
            .until
            .map(|until| moved_until(series, until, shift, to));
        if let Some(until) = until {
            let until = until.ok_or(Why::Unknown)?;
            *text = without(text, &["UNTIL"], Some(format!("UNTIL={until}")));
        }
    }
    let moment = |at: i64| series.moved(at, shift, to);
    for list in [&mut all.added, &mut all.left_out] {
        let there = list.iter().map(|at| moment(*at)).collect::<Option<_>>();
        *list = there.ok_or(Why::Unknown)?;
    }
    all.write(to).ok_or(Why::Unknown)
}

/// The one day that the rule names then instead. An error if it names days in another way.
fn by_days(rule: &Rule, first: Date, days: i64) -> Result<Option<Weekday>, Why> {
    let plain = rule.positions.is_empty() && rule.month_days.is_empty() && rule.months.is_empty();
    match rule.days.as_slice() {
        [] if plain => Ok(None),
        [(0, day)] if plain && rule.freq == Freq::Weekly && *day == first.weekday() => {
            Ok(Some(day.wrapping_add(days)))
        }
        _ => Err(Why::Days),
    }
}

fn moved_until(series: &Series<'_>, until: Until, shift: Shift, to: &Series<'_>) -> Option<String> {
    let stamp = |local: DateTime| local.strftime("%Y%m%dT%H%M%S").to_string();
    Some(match until {
        Until::Day(day) => compact(shift.of(day.at(0, 0, 0, 0))?.date()),
        Until::Local(local) => stamp(shift.of(local)?),
        // Whole days count in UTC here, as Google writes them.
        Until::Moment(at) if series.zone.is_none() => {
            let local = TimeZone::UTC.to_datetime(Timestamp::from_millisecond(at).ok()?);
            format!("{}Z", stamp(shift.of(local)?))
        }
        Until::Moment(at) => utc(series.moved(at, shift, to)?)?,
    })
}

/// A series that ends before one of its times, and what follows from that time on.
#[derive(Debug, PartialEq, Eq)]
pub struct Cut {
    pub before: Vec<String>,
    /// For a series that begins with that time.
    pub after: Vec<String>,
}

/// Cuts before the time that would begin at `at` if nobody had changed it. `cancelled` are
/// the times that don't happen although the lines don't say so.
pub fn cut(series: &Series<'_>, lines: &[String], at: i64, cancelled: &[i64]) -> Result<Cut, Why> {
    let all = Lines::read(series, lines)?;
    let (mut before, mut after) = (None, None);
    if let Some((text, rule)) = all.rule {
        let mut work = Work::new(WORK);
        let (count, next) = series.count(&rule, at, &mut work).ok_or(Why::Unknown)?;
        match next {
            // It ended before. This time is one that somebody added.
            None => before = Some(text),
            Some(next) if next == at => {
                let end = match series.zone {
                    Some(_) => utc(at - 1000),
                    None => series
                        .day(at)
                        .and_then(|day| Some(compact(day.yesterday().ok()?))),
                };
                let end = format!("UNTIL={}", end.ok_or(Why::Unknown)?);
                before = Some(without(&text, &["COUNT", "UNTIL"], Some(end)));
                let left = rule.count.map(|all| format!("COUNT={}", all - count));
                let gone: &[&str] = if left.is_some() { &["COUNT"] } else { &[] };
                after = Some(without(&text, gone, left));
            }
            // A series can only begin with a time that its rule names.
            Some(_) => return Err(Why::Unknown),
        }
    }
    let split = |moments: Vec<i64>| -> (Vec<i64>, Vec<i64>) {
        moments.into_iter().partition(|moment| *moment < at)
    };
    let ((added, mut added_after), (left_out, mut left_out_after)) =
        (split(all.added), split(all.left_out));
    added_after.retain(|moment| *moment != at);
    left_out_after.extend(cancelled.iter().filter(|moment| **moment > at));
    let write = |text: Option<String>, added, left_out| {
        let lines = Lines {
            rule: match text {
                Some(text) => Some((text.clone(), rule(&text).ok_or(Why::Unknown)?)),
                None => None,
            },
            added,
            left_out,
        };
        lines.write(series).ok_or(Why::Unknown)
    };
    Ok(Cut {
        before: write(before, added, left_out)?,
        after: write(after, added_after, left_out_after)?,
    })
}

/// Whether nothing of the series is left from this moment on.
pub fn is_over(series: &Series<'_>, lines: &[String], at: i64) -> bool {
    let Ok(all) = Lines::read(series, lines) else {
        return false;
    };
    let mut work = Work::new(WORK);
    let ruled = all.rule.is_some_and(|(_, rule)| {
        let count = series.count(&rule, at, &mut work);
        count.is_none_or(|(_, next)| next.is_some())
    });
    let first = series.at(series.first);
    !ruled && all.added.iter().chain(&first).all(|moment| *moment < at)
}

impl Series<'_> {
    /// This moment on the clock of the series.
    pub fn local(&self, at: i64) -> Option<DateTime> {
        let zone = self.zone.as_ref().map_or(&self.calendar, |(_, tz)| tz);
        Some(zone.to_datetime(Timestamp::from_millisecond(at).ok()?))
    }

    pub fn first(&self) -> DateTime {
        self.first
    }

    pub fn at_first(&self) -> Option<i64> {
        self.at(self.first)
    }

    /// The moment at which the series begins if that stays as it is: at this time on the clock of
    /// this zone. `None` if it begins at another one, or takes whole days.
    pub fn stays(&self, local: DateTime, zone: &TimeZone) -> Option<i64> {
        let is_same = self.zone.as_ref().is_some_and(|(_, own)| own == zone);
        self.begins.filter(|_| is_same && local == self.first)
    }

    /// Where a moment is when the series moves like this, and is `to` then.
    fn moved(&self, at: i64, shift: Shift, to: &Self) -> Option<i64> {
        let zone = |series: &Self| series.zone.as_ref().map(|(_, tz)| tz.clone());
        if shift == Shift::default() && zone(self) == zone(to) {
            return Some(at);
        }
        to.at(shift.of(self.local(at)?)?)
    }

    /// The same from one of its times on.
    pub fn from(&self, at: i64) -> Self {
        Self {
            first: self.local(at).unwrap_or(self.first),
            begins: self.begins.map(|_| at),
            zone: self.zone.clone(),
            calendar: self.calendar.clone(),
            length: self.length,
        }
    }

    /// How many times of the rule come before this moment, and the first that doesn't. `None`
    /// if that takes too long to find out.
    fn count(&self, rule: &Rule, at: i64, work: &mut Work) -> Option<(usize, Option<i64>)> {
        let start = self.first.date();
        let mut count = 0;
        for n in 0..MAX_PERIODS {
            let Some(first) = rule.begins(start, n) else {
                return Some((count, None));
            };
            if !work.take(rule.cost()) {
                return None;
            }
            for date in rule.period(start, first) {
                if date < start {
                    continue;
                }
                if rule.count.is_some_and(|most| count >= most) {
                    return Some((count, None));
                }
                let local = date.to_datetime(self.first.time());
                let time = self.at(local)?;
                if rule
                    .until
                    .is_some_and(|until| self.over(until, local, time))
                {
                    return Some((count, None));
                }
                if time >= at {
                    return Some((count, Some(time)));
                }
                count += 1;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::calendar::When;

    const HOUR: i64 = 3_600_000;

    fn at(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_millisecond()
    }
    fn time(at: i64) -> When {
        When::Time {
            at,
            zone: "Europe/Berlin".into(),
        }
    }
    fn day(date: &str) -> When {
        When::Day { date: date.into() }
    }
    fn lines(all: &[&str]) -> Vec<String> {
        all.iter().map(|line| (*line).to_owned()).collect()
    }

    /// All times of a series until 2029.
    fn all(start: &When, end: &When, lines: &[String]) -> Vec<i64> {
        let series = Series::new(start, end, "Europe/Berlin").unwrap();
        let range = (at("2026-01-01T00:00:00Z"), at("2029-01-01T00:00:00Z"));
        let mut work = Work::new(1_000_000);
        super::super::times(&series, lines, &[], range, 5000, &mut work).starts
    }

    /// Both halves have exactly the times of the whole, wherever it is cut.
    #[test]
    fn a_cut_loses_no_time_and_adds_none() {
        let start = time(at("2027-01-19T09:00:00Z"));
        let end = time(at("2027-01-19T10:00:00Z"));
        for own in [
            lines(&["RRULE:FREQ=DAILY;COUNT=90"]),
            lines(&["RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;WKST=SU;COUNT=20"]),
            lines(&[
                "RRULE:FREQ=WEEKLY;UNTIL=20270601T080000Z",
                "EXDATE:20270202T090000Z",
            ]),
            lines(&[
                "RRULE:FREQ=MONTHLY;BYDAY=3TU;COUNT=9",
                "RDATE:20270401T080000Z",
            ]),
            lines(&[
                "EXDATE;TZID=Europe/Berlin:20270216T100000",
                "RRULE:FREQ=WEEKLY;COUNT=12",
            ]),
        ] {
            let series = Series::new(&start, &end, "Europe/Berlin").unwrap();
            let whole = all(&start, &end, &own);
            assert!(whole.len() > 5, "{own:?}");
            for (n, moment) in whole.iter().enumerate().skip(1) {
                let Ok(cut) = cut(&series, &own, *moment, &[]) else {
                    // The one that was added isn't in the rule.
                    assert!(own.iter().any(|line| line.starts_with("RDATE")));
                    continue;
                };
                assert_eq!(all(&start, &end, &cut.before), whole[..n], "{cut:?}");
                let (start, end) = (time(*moment), time(moment + HOUR));
                assert_eq!(all(&start, &end, &cut.after), whole[n..], "{cut:?}");
            }
        }
    }

    #[test]
    fn whole_days_are_cut_by_the_day() {
        let (start, end) = (day("2027-01-19"), day("2027-01-20"));
        let series = Series::new(&start, &end, "Europe/Berlin").unwrap();
        let own = lines(&["RRULE:FREQ=WEEKLY;COUNT=5"]);
        // Midnight in Berlin.
        let third = at("2027-02-01T23:00:00Z");
        let gone = at("2027-02-08T23:00:00Z");
        let cut = cut(&series, &own, third, &[gone]).unwrap();
        assert_eq!(cut.before, ["RRULE:FREQ=WEEKLY;UNTIL=20270201"]);
        assert_eq!(
            cut.after,
            ["RRULE:FREQ=WEEKLY;COUNT=3", "EXDATE;VALUE=DATE:20270209"]
        );
    }

    #[test]
    fn what_is_not_understood_is_not_cut() {
        let start = at("2027-01-19T09:00:00Z");
        let (start, end) = (time(start), time(start + HOUR));
        let series = Series::new(&start, &end, "Europe/Berlin").unwrap();
        let next = at("2027-01-20T09:00:00Z");
        for own in [
            &["RRULE:FREQ=DAILY;BYHOUR=9"][..],
            &["RRULE:FREQ=DAILY", "EXRULE:FREQ=WEEKLY"],
            &["RRULE:FREQ=DAILY", "RRULE:FREQ=WEEKLY"],
        ] {
            let own = lines(own);
            assert_eq!(cut(&series, &own, next, &[]), Err(Why::Unknown), "{own:?}");
            assert!(!is_over(&series, &own, next));
            assert_eq!(leaving_out(&series, &own, &[next]), Err(Why::Unknown));
        }
        // Nothing happens at that time.
        let own = lines(&["RRULE:FREQ=WEEKLY"]);
        assert_eq!(cut(&series, &own, next, &[]), Err(Why::Unknown));
    }

    #[test]
    fn a_series_that_was_cut_is_over() {
        let start = time(at("2027-01-19T09:00:00Z"));
        let end = time(at("2027-01-19T10:00:00Z"));
        let series = Series::new(&start, &end, "Europe/Berlin").unwrap();
        let own = lines(&["RRULE:FREQ=DAILY"]);
        let moment = at("2027-03-30T08:00:00Z");
        assert!(!is_over(&series, &own, moment));
        let cut = cut(&series, &own, moment, &[]).unwrap();
        assert!(is_over(&series, &cut.before, moment));
        assert!(!is_over(&series, &cut.before, moment - 24 * HOUR));
    }

    /// The whole series an hour and a half later and on the next day, over a clock change.
    #[test]
    fn a_rule_moves_with_its_times() {
        let start = at("2027-03-02T09:00:00Z");
        let old = (time(start), time(start + HOUR));
        let series = Series::new(&old.0, &old.1, "Europe/Berlin").unwrap();
        let begin = at("2027-03-03T10:30:00Z");
        let new = (time(begin), time(begin + HOUR));
        let to = Series::new(&new.0, &new.1, "Europe/Berlin").unwrap();
        let shift = Shift::between(series.first(), to.first()).unwrap();
        let own = lines(&[
            "RRULE:FREQ=WEEKLY;BYDAY=TU;UNTIL=20270504T080000Z",
            "EXDATE:20270330T080000Z",
        ]);
        let there = moved(&series, &own, shift, &to).unwrap();
        assert_eq!(
            there,
            [
                "RRULE:FREQ=WEEKLY;BYDAY=WE;UNTIL=20270505T093000Z",
                "EXDATE:20270331T093000Z",
            ]
        );
        let (before, after) = (all(&old.0, &old.1, &own), all(&new.0, &new.1, &there));
        assert_eq!(before.len(), after.len());
        let apart = before.iter().zip(&after).map(|(old, new)| new - old);
        assert!(apart.into_iter().all(|apart| apart == 51 * HOUR / 2));
    }

    /// Clocks go back in Berlin on 31 October 2027, so 2:30 comes twice. Nothing changes but how
    /// long each time takes.
    #[test]
    fn a_moment_in_the_hour_that_comes_twice_stays_the_one_it_is() {
        let second = at("2027-10-31T02:30:00+01:00");
        let old = (time(second), time(second + HOUR));
        let new = (time(second), time(second + 2 * HOUR));
        let series = Series::new(&old.0, &old.1, "Europe/Berlin").unwrap();
        let to = Series::new(&new.0, &new.1, "Europe/Berlin").unwrap();
        let own = lines(&[
            "RRULE:FREQ=WEEKLY;UNTIL=20271031T013000Z",
            "EXDATE:20271031T013000Z",
        ]);
        let there = moved(&series, &own, Shift::default(), &to).unwrap();
        assert_eq!(there, own);

        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        let first = series.first();
        assert_eq!(series.at_first(), Some(second));
        assert_eq!(series.stays(first, &berlin), Some(second));
        assert_eq!(series.stays(first, &TimeZone::UTC), None);
        let later = Shift::between(first, first.date().at(3, 0, 0, 0)).unwrap();
        assert_eq!(series.stays(later.of(first).unwrap(), &berlin), None);

        // The half that goes on from such a time begins with it.
        let start = at("2027-10-24T02:30:00+02:00");
        let whole = (time(start), time(start + HOUR));
        let series = Series::new(&whole.0, &whole.1, "Europe/Berlin").unwrap();
        assert_eq!(series.from(second).at_first(), Some(second));
    }

    /// The day and the clock can move in opposite directions.
    #[test]
    fn a_later_day_and_an_earlier_hour_are_both_kept() {
        let local = |text: &str| text.parse::<DateTime>().unwrap();
        let old = local("2027-03-02T10:00");
        for new in [
            "2027-03-03T08:15",
            "2027-03-03T11:15",
            "2027-03-01T08:15",
            "2027-03-01T11:15",
            "2027-03-02T08:15",
        ] {
            let shift = Shift::between(old, local(new)).unwrap();
            assert_eq!(shift.of(old), Some(local(new)), "{new}");
        }

        let start = at("2027-03-02T09:00:00Z");
        let before = (time(start), time(start + HOUR));
        let series = Series::new(&before.0, &before.1, "Europe/Berlin").unwrap();
        let begin = at("2027-03-03T07:15:00Z");
        let after = (time(begin), time(begin + HOUR));
        let to = Series::new(&after.0, &after.1, "Europe/Berlin").unwrap();
        let shift = Shift::between(series.first(), to.first()).unwrap();
        let own = lines(&["RRULE:FREQ=DAILY;COUNT=5", "EXDATE:20270304T090000Z"]);
        let there = moved(&series, &own, shift, &to).unwrap();
        let expected = ["RRULE:FREQ=DAILY;COUNT=5", "EXDATE:20270305T071500Z"];
        assert_eq!(there, expected);
    }

    #[test]
    fn days_that_a_rule_names_stay_where_they_are() {
        let start = at("2027-03-02T09:00:00Z");
        let old = (time(start), time(start + HOUR));
        let series = Series::new(&old.0, &old.1, "Europe/Berlin").unwrap();
        let shifted = |hours: i64| {
            let begin = start + hours * HOUR;
            let new = (time(begin), time(begin + HOUR));
            let to = Series::new(&new.0, &new.1, "Europe/Berlin").unwrap();
            let shift = Shift::between(series.first(), to.first()).unwrap();
            move |rule: &str| {
                let to = Series::new(&new.0, &new.1, "Europe/Berlin").unwrap();
                let start = at("2027-03-02T09:00:00Z");
                let old = (time(start), time(start + HOUR));
                let series = Series::new(&old.0, &old.1, "Europe/Berlin").unwrap();
                moved(&series, &lines(&[rule]), shift, &to)
            }
        };
        let (day, hour) = (shifted(24), shifted(1));
        for rule in [
            "RRULE:FREQ=WEEKLY;BYDAY=TU,TH",
            "RRULE:FREQ=MONTHLY;BYDAY=1TU",
            "RRULE:FREQ=MONTHLY;BYMONTHDAY=2",
            "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=TU",
        ] {
            assert_eq!(day(rule), Err(Why::Days), "{rule}");
            // Another hour is no problem.
            assert_eq!(hour(rule), Ok(lines(&[rule])), "{rule}");
        }
        for rule in ["RRULE:FREQ=DAILY;COUNT=3", "RRULE:FREQ=MONTHLY"] {
            assert_eq!(day(rule), Ok(lines(&[rule])));
        }
    }
}
