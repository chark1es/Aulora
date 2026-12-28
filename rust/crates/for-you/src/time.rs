//! Days and times as the reader's own.

use jiff::{Timestamp, ToSpan, Zoned, tz::TimeZone};

/// How many minutes the local time is ahead of UTC now.
pub(crate) fn ahead(zone: &TimeZone) -> i32 {
    zone.to_offset(Timestamp::now()).seconds() / 60
}

/// When something is, in few words. The time of day is always there.
pub(crate) fn words(at: i64, now: i64, zone: &TimeZone) -> String {
    let local = |at: i64| {
        let time = Timestamp::from_millisecond(at).unwrap_or_default();
        time.to_zoned(zone.clone())
    };
    let (at, now) = (local(at), local(now));
    let time = at.strftime("%H:%M");
    let day = at.date();
    let near = |days: i64| {
        let other = now.date().checked_add(days.days());
        other.is_ok_and(|other| other == day)
    };
    if near(0) {
        time.to_string()
    } else if near(-1) {
        format!("Yesterday, {time}")
    } else if near(1) {
        format!("Tomorrow, {time}")
    } else if at.year() == now.year() {
        format!("{}, {time}", at.strftime("%-d %B"))
    } else {
        format!("{}, {time}", at.strftime("%-d %B %Y"))
    }
}

/// The next eight o'clock in the morning.
pub(crate) fn morning(now: &Zoned) -> Option<i64> {
    let eight = |day: &Zoned| day.date().at(8, 0, 0, 0).to_zoned(now.time_zone().clone());
    let today = eight(now).ok()?;
    let next = if today > *now {
        today
    } else {
        eight(&now.tomorrow().ok()?).ok()?
    };
    Some(next.timestamp().as_millisecond())
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn a_day_has_a_name_while_it_is_near() {
        let zone = TimeZone::UTC;
        let at = |day: i8, hour: i8| {
            let time = date(2027, 1, day).at(hour, 5, 0, 0);
            let time = time.to_zoned(TimeZone::UTC).unwrap();
            time.timestamp().as_millisecond()
        };
        let now = at(15, 12);
        assert_eq!(words(at(15, 8), now, &zone), "08:05");
        assert_eq!(words(at(14, 23), now, &zone), "Yesterday, 23:05");
        assert_eq!(words(at(16, 0), now, &zone), "Tomorrow, 00:05");
        assert_eq!(words(at(20, 9), now, &zone), "20 January, 09:05");
        assert_eq!(words(0, now, &zone), "1 January 1970, 00:00");
    }

    #[test]
    fn the_next_morning_can_be_today() {
        let at = |day: i8, hour: i8| {
            let time = date(2027, 1, day).at(hour, 0, 0, 0);
            time.to_zoned(TimeZone::UTC).unwrap()
        };
        let next = |now: Zoned| morning(&now).unwrap();
        assert_eq!(next(at(15, 6)), at(15, 8).timestamp().as_millisecond());
        assert_eq!(next(at(15, 8)), at(16, 8).timestamp().as_millisecond());
        assert_eq!(next(at(31, 23)) % 86_400_000, 8 * 3_600_000);
    }
}
