//! Times as people read them, where the reader is.

use jiff::{Timestamp, tz::TimeZone};

/// Such as `28 Dec 2026, 14:05`.
pub fn moment(at: i64) -> String {
    let time = Timestamp::from_millisecond(at).unwrap_or_default();
    let time = time.to_zoned(TimeZone::system());
    time.strftime("%-d %b %Y, %H:%M").to_string()
}

/// How long ago, in the largest whole unit.
pub fn ago(seen: i64, now: i64) -> String {
    let minutes = (now - seen).max(0) / 60_000;
    let (count, unit) = match minutes {
        0..5 => return "just now".into(),
        5..60 => (minutes, "minute"),
        60..1_440 => (minutes / 60, "hour"),
        _ => (minutes / 1_440, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

/// The first moment of a day that someone typed as `2026-12-28`, or of the one after it.
pub fn day(text: &str, end: bool) -> Option<i64> {
    let day: jiff::civil::Date = text.trim().parse().ok()?;
    let day = if end { day.tomorrow().ok()? } else { day };
    let first = day.to_zoned(TimeZone::system()).ok()?;
    Some(first.timestamp().as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_since_something_is_short() {
        const MINUTE: i64 = 60_000;
        for (minutes, words) in [
            (-3, "just now"),
            (4, "just now"),
            (5, "5 minutes ago"),
            (60, "1 hour ago"),
            (23 * 60 + 59, "23 hours ago"),
            (24 * 60, "1 day ago"),
            (40 * 24 * 60, "40 days ago"),
        ] {
            assert_eq!(ago(0, minutes * MINUTE), words);
        }
    }

    #[test]
    fn a_day_has_a_beginning_and_an_end() {
        let (begins, ends) = (day(" 2026-12-28 ", false), day("2026-12-28", true));
        assert_eq!(ends, day("2026-12-29", false));
        assert!(ends.unwrap() - begins.unwrap() >= 23 * 3_600_000);
        assert_eq!(day("yesterday", false), None);
    }
}
