//! Days and clock times, and which moment they are where the reader is.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;
/// Minutes from midnight to midnight.
pub const FULL: u16 = 24 * 60;

/// How many milliseconds the reader's clocks are ahead of UTC at a moment. Native apps ask
/// their time zone database, and a page asks the browser.
pub type Offset<'a> = &'a dyn Fn(i64) -> i64;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// A day in the Gregorian calendar, counted from 1 January 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i32);

impl Date {
    /// Nothing if there is no such day.
    pub fn new(year: i32, month: i32, day: i32) -> Option<Self> {
        let real = (1..=9999).contains(&year) && (1..=12).contains(&month);
        let date = Self::count(year, month, day);
        (real && (1..=31).contains(&day) && date.parts() == (year, month, day)).then_some(date)
    }

    /// Years start in March here, so a leap day is the last day of its year.
    fn count(year: i32, month: i32, day: i32) -> Self {
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let year = year.rem_euclid(400);
        let from_march = (month + 9) % 12;
        let day = (153 * from_march + 2) / 5 + day - 1;
        Self(era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468)
    }

    /// Year, month from 1 and day from 1.
    pub fn parts(self) -> (i32, i32, i32) {
        let days = self.0 + 719_468;
        let era = days.div_euclid(146_097);
        let days = days.rem_euclid(146_097);
        let year = (days - days / 1460 + days / 36_524 - days / 146_096) / 365;
        let day = days - (365 * year + year / 4 - year / 100);
        let from_march = (5 * day + 2) / 153;
        let month = (from_march + 2) % 12 + 1;
        let year = era * 400 + year + i32::from(month <= 2);
        (year, month, day - (153 * from_march + 2) / 5 + 1)
    }

    /// Reads `2027-03-01`, as the server and links write it.
    pub fn parse(text: &str) -> Option<Self> {
        let number = |part: &str, long: usize| {
            let plain = part.len() == long && part.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| part.parse().ok()).flatten()
        };
        let mut parts = text.split('-');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        Self::new(number(year, 4)?, number(month, 2)?, number(day, 2)?)
    }

    pub fn plus(self, days: i32) -> Self {
        Self(self.0 + days)
    }

    /// How many days later `other` is.
    pub fn until(self, other: Self) -> i32 {
        other.0 - self.0
    }

    /// The same day in another month, or that month's last day.
    pub fn plus_months(self, months: i32) -> Self {
        let (year, month, day) = self.parts();
        let start = |months: i32| {
            let months = year * 12 + month - 1 + months;
            Self::count(months.div_euclid(12), months.rem_euclid(12) + 1, 1)
        };
        start(months).plus(day - 1).min(start(months + 1).plus(-1))
    }

    pub fn month_start(self) -> Self {
        self.plus(1 - self.parts().2)
    }

    /// From 0, which is Sunday.
    pub fn weekday(self) -> u8 {
        // Day 0 was a Thursday.
        (self.0 + 4).rem_euclid(7) as u8
    }

    /// The day on or before this one with which weeks begin. `first` is as in
    /// [`Date::weekday`].
    pub fn week_start(self, first: u8) -> Self {
        let into = (i32::from(self.weekday()) - i32::from(first)).rem_euclid(7);
        self.plus(-into)
    }

    pub fn weekday_name(self) -> &'static str {
        WEEKDAYS[usize::from(self.weekday())]
    }

    pub fn month_name(self) -> &'static str {
        MONTHS[self.parts().1 as usize - 1]
    }

    /// Such as "Wednesday, 24 June", with the year if it isn't that of `today`.
    pub fn long(self, today: Self) -> String {
        format!("{}, {}", self.weekday_name(), self.short(today))
    }

    /// Such as "24 June", with the year if it isn't that of `today`.
    pub fn short(self, today: Self) -> String {
        let (year, _, day) = self.parts();
        let month = self.month_name();
        if year == today.parts().0 {
            format!("{day} {month}")
        } else {
            format!("{day} {month} {year}")
        }
    }

    /// "Today", "Tomorrow" and "Yesterday", and otherwise as [`Date::long`].
    pub fn near(self, today: Self) -> String {
        match today.until(self) {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            -1 => "Yesterday".into(),
            _ => self.long(today),
        }
    }
}

/// `2027-03-01`.
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.parts();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("not a day"))
    }
}

/// Reads "9", "9:30", "21:30" or "9:30 pm" as minutes after midnight.
pub fn read_clock(text: &str) -> Option<u16> {
    let text = text.trim().to_lowercase();
    let (clock, half) = if let Some(clock) = text.strip_suffix("am") {
        (clock.trim_end(), Some(0))
    } else if let Some(clock) = text.strip_suffix("pm") {
        (clock.trim_end(), Some(12))
    } else {
        (text.as_str(), None)
    };
    let number = |digits: &str| {
        let valid = matches!(digits.len(), 1 | 2) && digits.bytes().all(|b| b.is_ascii_digit());
        valid.then(|| digits.parse::<u16>().ok()).flatten()
    };
    let (hour, minute) = match clock.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (number(hour)?, number(minute)?),
        Some(_) => return None,
        None => (number(clock)?, 0),
    };
    let hour = match half {
        Some(half) if (1..=12).contains(&hour) => hour % 12 + half,
        None if hour < 24 => hour,
        _ => return None,
    };
    (minute < 60).then_some(hour * 60 + minute)
}

/// Such as `09:30`, as messages show it.
pub fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// The day and the minutes after midnight of a moment.
pub fn local(at: i64, offset: Offset) -> (Date, u16) {
    let there = at.saturating_add(offset(at));
    let day = i32::try_from(there.div_euclid(DAY)).unwrap_or_default();
    (Date(day), (there.rem_euclid(DAY) / MINUTE) as u16)
}

/// When the minute began that the clocks show then.
pub(crate) fn whole_minute(at: i64, offset: Offset) -> i64 {
    at - at.saturating_add(offset(at)).rem_euclid(MINUTE)
}

/// Which moment a clock time of a day is. Twice a year that isn't a simple question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Once(i64),
    /// The clocks went back, so they show it twice.
    Twice(i64, i64),
    /// The clocks skip it. This moment is as much later as they skip.
    Skipped(i64),
}

impl Moment {
    /// The first of two.
    pub fn first(self) -> i64 {
        match self {
            Self::Once(at) | Self::Twice(at, _) | Self::Skipped(at) => at,
        }
    }
}

pub fn moment(date: Date, minutes: u16, offset: Offset) -> Moment {
    let there = i64::from(date.0) * DAY + i64::from(minutes) * MINUTE;
    // No place changes its clocks twice within two days.
    let early = there - offset(there - DAY);
    let late = there - offset(there + DAY);
    let fits = |at: i64| at + offset(at) == there;
    match (fits(early), fits(late)) {
        (true, true) if early != late => Moment::Twice(early.min(late), early.max(late)),
        (true, _) => Moment::Once(early),
        (false, true) => Moment::Once(late),
        (false, false) => Moment::Skipped(early),
    }
}

/// Its first moment, which isn't midnight everywhere.
pub fn start_of(date: Date, offset: Offset) -> i64 {
    moment(date, 0, offset).first()
}

/// Reads `2027-03-01T09:30:00Z`, as GitHub writes it. Parts of a second don't count.
pub fn read_moment(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let mut parts = time.split('.').next()?.split(':');
    let mut part = |limit: i64| {
        let part = parts.next()?;
        let plain = part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
        let number = plain.then(|| part.parse::<i64>().ok()).flatten()?;
        (number < limit).then_some(number)
    };
    let (hours, minutes, seconds) = (part(24)?, part(60)?, part(61)?);
    let day = i64::from(Date::parse(date)?.0) * DAY;
    Some(day + hours * HOUR + minutes * MINUTE + seconds * 1000)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn date(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    pub fn utc(_: i64) -> i64 {
        0
    }

    /// Berlin in 2027: two hours ahead from 28 March 01:00 to 31 October 01:00 in UTC.
    pub fn berlin(at: i64) -> i64 {
        let summer = start_of(date("2027-03-28"), &utc) + HOUR;
        let winter = start_of(date("2027-10-31"), &utc) + HOUR;
        if (summer..winter).contains(&at) {
            2 * HOUR
        } else {
            HOUR
        }
    }

    #[test]
    fn days_are_counted_as_the_calendar_does() {
        assert_eq!(date("1970-01-01"), Date(0));
        assert_eq!(date("2027-03-01").weekday_name(), "Monday");
        let mut day = date("1999-12-31");
        for next in ["2000-01-01", "2000-01-02"] {
            day = day.plus(1);
            assert_eq!(day.to_string(), next);
        }
        assert_eq!(date("2028-02-28").plus(1).to_string(), "2028-02-29");
        assert_eq!(date("2027-02-28").plus(1).to_string(), "2027-03-01");
        let every = (0..200_000).map(|day| Date(day - 50_000));
        for day in every {
            let (year, month, of_month) = day.parts();
            assert_eq!(Date::new(year, month, of_month), Some(day));
        }
    }

    #[test]
    fn only_real_days_can_be_read() {
        for text in [
            "2027-02-29",
            "2027-13-01",
            "2027-00-10",
            "2027-1-1",
            "2027-01-01-01",
            "+027-01-01",
            "0000-01-01",
            "",
        ] {
            assert_eq!(Date::parse(text), None, "{text}");
        }
    }

    #[test]
    fn months_keep_the_day_or_use_the_last_one() {
        let end = date("2027-12-31");
        assert_eq!(end.plus_months(2), date("2028-02-29"));
        assert_eq!(end.plus_months(-1), date("2027-11-30"));
        assert_eq!(end.plus_months(-12), date("2026-12-31"));
        assert_eq!(end.month_start(), date("2027-12-01"));
    }

    #[test]
    fn weeks_begin_where_the_reader_says() {
        let wednesday = date("2027-03-03");
        assert_eq!(wednesday.week_start(1), date("2027-03-01"));
        assert_eq!(wednesday.week_start(0), date("2027-02-28"));
        assert_eq!(wednesday.week_start(6), date("2027-02-27"));
        let monday = date("2027-03-01");
        assert_eq!(monday.week_start(1), monday);
    }

    #[test]
    fn days_have_names() {
        let today = date("2027-06-24");
        assert_eq!(today.near(today), "Today");
        assert_eq!(today.plus(1).near(today), "Tomorrow");
        assert_eq!(today.plus(-1).near(today), "Yesterday");
        assert_eq!(today.plus(2).near(today), "Saturday, 26 June");
        assert_eq!(date("2028-01-01").long(today), "Saturday, 1 January 2028");
    }

    #[test]
    fn clock_times_are_read_as_people_write_them() {
        for (text, expected) in [
            ("9", "09:00"),
            (" 9:30 ", "09:30"),
            ("0:05", "00:05"),
            ("9:30 PM", "21:30"),
            ("12am", "00:00"),
            ("12 pm", "12:00"),
        ] {
            assert_eq!(clock(read_clock(text).unwrap()), expected, "{text}");
        }
        for text in ["", "24", "9:60", "9:5", "13pm", "0am", "+9", "noon", "930"] {
            assert_eq!(read_clock(text), None, "{text}");
        }
    }

    #[test]
    fn a_time_that_the_clocks_skip_or_show_twice_is_a_moment_all_the_same() {
        let spring = date("2027-03-28");
        let at = moment(spring, 150, &berlin);
        // Half past two doesn't exist that night, and it becomes half past three.
        assert!(matches!(at, Moment::Skipped(_)));
        assert_eq!(local(at.first(), &berlin), (spring, 210));

        let autumn = date("2027-10-31");
        let Moment::Twice(first, second) = moment(autumn, 150, &berlin) else {
            panic!("only once");
        };
        assert_eq!(second - first, HOUR);
        assert_eq!(local(first, &berlin), local(second, &berlin));

        for day in [spring, autumn, date("2027-07-01"), date("2027-01-01")] {
            for minutes in [0, 60, 240, 720, 1439] {
                let at = moment(day, minutes, &berlin);
                assert!(matches!(at, Moment::Once(_)), "{day} {minutes}");
                assert_eq!(local(at.first(), &berlin), (day, minutes));
            }
        }
        let length = start_of(spring.plus(1), &berlin) - start_of(spring, &berlin);
        assert_eq!(length, 23 * HOUR);
    }

    #[test]
    fn moments_are_read_as_github_writes_them() {
        assert_eq!(read_moment("1970-01-02T00:00:01Z"), Some(DAY + 1000));
        assert_eq!(read_moment("1970-01-01T01:02:03.456Z"), Some(3_723_000));
        for text in [
            "1970-01-01",
            "1970-01-01T25:00:00Z",
            "1970-01-01T01:00Z",
            "x",
        ] {
            assert_eq!(read_moment(text), None, "{text}");
        }
    }

    #[test]
    fn a_day_is_stored_as_text() {
        let day = date("2027-03-01");
        let text = serde_json::to_string(&day).unwrap();
        assert_eq!(text, "\"2027-03-01\"");
        assert_eq!(serde_json::from_str::<Date>(&text).unwrap(), day);
        assert!(serde_json::from_str::<Date>("\"soon\"").is_err());
    }
}
