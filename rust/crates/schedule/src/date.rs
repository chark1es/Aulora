//! Calendar days and clock times, without time zones or a system clock.
use std::fmt;

/// The day the sample workspace is set in. Chat shows the same one.
pub const TODAY: Date = Date::new(2026, 6, 24);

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
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i32);

impl Date {
    /// The caller passes a real month and day. Years start in March here, so
    /// a leap day is the last day of its year.
    pub(crate) const fn new(year: i32, month: i32, day: i32) -> Self {
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let year = year.rem_euclid(400);
        let from_march = (month + 9) % 12;
        let day = (153 * from_march + 2) / 5 + day - 1;
        Self(era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468)
    }

    /// Year, month from 1 and day from 1.
    const fn parts(self) -> (i32, i32, i32) {
        let days = self.0 + 719_468;
        let era = days.div_euclid(146_097);
        let days = days.rem_euclid(146_097);
        let year = (days - days / 1460 + days / 36_524 - days / 146_096) / 365;
        let day = days - (365 * year + year / 4 - year / 100);
        let from_march = (5 * day + 2) / 153;
        let month = (from_march + 2) % 12 + 1;
        let year = era * 400 + year + (month <= 2) as i32;
        (year, month, day - (153 * from_march + 2) / 5 + 1)
    }

    /// Day of the month, from 1.
    pub const fn day(self) -> i32 {
        self.parts().2
    }

    pub const fn plus(self, days: i32) -> Self {
        Self(self.0 + days)
    }

    /// The same day in another month, or that month's last day.
    pub fn plus_months(self, months: i32) -> Self {
        let (year, month, day) = self.parts();
        let start = |months: i32| {
            let months = year * 12 + month - 1 + months;
            Self::new(months.div_euclid(12), months.rem_euclid(12) + 1, 1)
        };
        start(months).plus(day - 1).min(start(months + 1).plus(-1))
    }

    pub const fn month_start(self) -> Self {
        self.plus(1 - self.day())
    }

    /// The Sunday on or before this day.
    pub const fn week_start(self) -> Self {
        // Day 0 was a Thursday.
        self.plus(-(self.0 + 4).rem_euclid(7))
    }

    /// Such as "June 2026".
    pub fn month_name(self) -> String {
        let (year, month, _) = self.parts();
        format!("{} {year}", MONTHS[month as usize - 1])
    }
}

/// Such as "Wednesday, June 24". Other years than the sample's are named.
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.parts();
        let weekday = WEEKDAYS[(self.0 + 4).rem_euclid(7) as usize];
        write!(f, "{weekday}, {} {day}", MONTHS[month as usize - 1])?;
        if year != TODAY.parts().0 {
            write!(f, ", {year}")?;
        }
        Ok(())
    }
}

/// Minutes after midnight.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(pub(crate) u16);

pub(crate) const MIDNIGHT: u16 = 24 * 60;

impl Time {
    /// Reads "9", "9:30", "21:30" or "9:30 pm".
    pub fn parse(text: &str) -> Option<Self> {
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
        (minute < 60).then_some(Self(hour * 60 + minute))
    }
}

/// The 24-hour clock, as the rest of the sample uses.
impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.0 / 60 % 24, self.0 % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_days() {
        assert_eq!(Date::new(1970, 1, 1), Date(0));
        assert_eq!(TODAY.to_string(), "Wednesday, June 24");
        assert_eq!(Date::new(2026, 7, 18).to_string(), "Saturday, July 18");
        assert_eq!(
            Date::new(2000, 2, 29).to_string(),
            "Tuesday, February 29, 2000"
        );
        assert_eq!(TODAY.month_name(), "June 2026");
        assert_eq!(TODAY.week_start(), Date::new(2026, 6, 21));
        assert_eq!(TODAY.week_start().week_start(), TODAY.week_start());
        assert_eq!(TODAY.month_start(), Date::new(2026, 6, 1));
    }

    #[test]
    fn every_day_of_four_centuries_follows_the_last() {
        let mut date = Date::new(1900, 1, 1);
        let (mut year, mut month, mut day) = date.parts();
        assert_eq!((year, month, day), (1900, 1, 1));
        while year < 2300 {
            assert_eq!(Date::new(year, month, day), date);
            date = date.plus(1);
            let next = date.parts();
            if next.2 == 1 {
                assert!(day >= 28);
                (year, month) = if month == 12 {
                    (year + 1, 1)
                } else {
                    (year, month + 1)
                };
                day = 1;
            } else {
                day += 1;
            }
            assert_eq!(next, (year, month, day));
        }
    }

    #[test]
    fn months_keep_the_day_or_use_the_last_one() {
        let end = Date::new(2027, 12, 31);
        assert_eq!(end.plus_months(1), Date::new(2028, 1, 31));
        assert_eq!(end.plus_months(2), Date::new(2028, 2, 29));
        assert_eq!(end.plus_months(-1), Date::new(2027, 11, 30));
        assert_eq!(end.plus_months(-12), Date::new(2026, 12, 31));
    }

    #[test]
    fn times() {
        for (text, expected) in [
            ("9", "09:00"),
            (" 9:30 ", "09:30"),
            ("0:05", "00:05"),
            ("23:59", "23:59"),
            ("9:30 PM", "21:30"),
            ("12am", "00:00"),
            ("12 pm", "12:00"),
        ] {
            assert_eq!(Time::parse(text).unwrap().to_string(), expected, "{text}");
        }
        for text in [
            "", "24", "9:60", "9:5", "13pm", "0am", "+9", "9:+5", "noon", ":30", "930", "٩",
        ] {
            assert_eq!(Time::parse(text), None, "{text}");
        }
    }
}
