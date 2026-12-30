//! How times and amounts are written wherever they show up here.

use crate::day::{DAY, HOUR, MINUTE, Offset, local};

/// Instead of the form that somebody wanted, because another one isn't finished.
pub const DRAFTED: &str = "This is a draft that you began before. Save or discard it first.";

pub fn count(number: u64, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

/// How long something lasts, such as "1 h 30 min" or "2 days".
pub fn length(ms: i64) -> String {
    let minutes = ms.max(0) / MINUTE;
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest) {
        (0, _) => format!("{minutes} min"),
        (24.., 0) if hours % 24 == 0 => count(hours.unsigned_abs() / 24, "day", "days"),
        (_, 0) => format!("{hours} h"),
        _ => format!("{hours} h {rest} min"),
    }
}

/// When something happened, such as "5 minutes ago", and the day once that says more.
pub fn ago(at: i64, now: i64, offset: Offset) -> String {
    let passed = now - at;
    let whole = |unit: i64| (passed / unit).unsigned_abs();
    match passed {
        // The clocks of two computers are never quite the same.
        ..MINUTE => "just now".into(),
        MINUTE..HOUR => format!("{} ago", count(whole(MINUTE), "minute", "minutes")),
        HOUR..DAY => format!("{} ago", count(whole(HOUR), "hour", "hours")),
        _ if passed < 7 * DAY => format!("{} ago", count(whole(DAY), "day", "days")),
        _ => format!("on {}", local(at, offset).0.short(local(now, offset).0)),
    }
}

/// How long it is until something, such as "in 5 min", and "now" in the last minute.
pub fn ahead(at: i64, now: i64) -> String {
    let left = at - now;
    if left < MINUTE {
        return "now".into();
    }
    // Above a day, minutes only distract.
    let round = |unit: i64| left.div_euclid(unit) * unit;
    match left {
        ..HOUR => format!("in {}", length(round(MINUTE))),
        HOUR..DAY => format!("in {}", length(round(MINUTE))),
        _ => format!("in {}", length(round(DAY))),
    }
}

/// Under old content, how old it is. `None` if it was never read.
pub fn as_of(at: Option<i64>, now: i64, offset: Offset) -> String {
    match at {
        Some(at) => format!("Last updated {}", ago(at, now, offset)),
        None => "Not loaded yet".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::day::{
        start_of,
        tests::{date, utc},
    };

    #[test]
    fn lengths_are_short() {
        for (minutes, words) in [
            (0, "0 min"),
            (45, "45 min"),
            (60, "1 h"),
            (90, "1 h 30 min"),
            (24 * 60, "1 day"),
            (48 * 60, "2 days"),
            (36 * 60, "36 h"),
        ] {
            assert_eq!(length(minutes * MINUTE), words);
        }
    }

    #[test]
    fn the_past_and_the_future_are_told_in_the_largest_unit() {
        let now = start_of(date("2027-06-24"), &utc);
        for (passed, words) in [
            (-5000, "just now"),
            (59_999, "just now"),
            (MINUTE, "1 minute ago"),
            (3 * HOUR, "3 hours ago"),
            (6 * DAY, "6 days ago"),
            (7 * DAY, "on 17 June"),
            (200 * DAY, "on 6 December 2026"),
        ] {
            assert_eq!(ago(now - passed, now, &utc), words);
        }
        for (left, words) in [
            (-1, "now"),
            (59_999, "now"),
            (5 * MINUTE + 1, "in 5 min"),
            (130 * MINUTE, "in 2 h 10 min"),
            (30 * HOUR, "in 1 day"),
        ] {
            assert_eq!(ahead(now + left, now), words);
        }
        assert_eq!(as_of(None, now, &utc), "Not loaded yet");
    }
}
