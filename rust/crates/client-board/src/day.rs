//! The dates of a card. They are whole days in UTC, as in 1.x: a card starts
//! when its first day does, and is due when its last day ends. So everyone sees
//! the same day, wherever they are.

const DAY: i64 = 86_400_000;

/// `2026-12-28` as days since 1970. `None` if there is no such day.
fn days(text: &str) -> Option<i64> {
    let shape = text.len() == 10
        && text.bytes().enumerate().all(|(at, byte)| match at {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    let part = |from: usize, to: usize| text[from..to].parse::<i64>().ok();
    let (year, month, day) = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    // Counts years from March, so that a leap day is the last one.
    let shifted = if month > 2 { year } else { year - 1 };
    let (era, of_era) = (shifted.div_euclid(400), shifted.rem_euclid(400));
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let found = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    // A day that doesn't exist comes back as another one.
    (written(found) == text).then_some(found)
}

fn written(days: i64) -> String {
    let shifted = days + 719_468;
    let (era, of_era) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// When a card starts that starts on this day.
pub fn start_of(day: &str) -> Option<i64> {
    Some(days(day)? * DAY)
}

/// When a card is due that is due on this day.
pub fn due_on(day: &str) -> Option<i64> {
    Some(days(day)? * DAY + DAY - 1000)
}

/// The day of a start or a due date, `2026-12-28`.
pub fn day_of(at: i64) -> String {
    written(at.div_euclid(DAY))
}

/// How many days are left until this day is over. Zero is today, and less is
/// too late. `now` is the server's time.
pub fn days_left(due: i64, now: i64) -> i64 {
    due.div_euclid(DAY) - now.div_euclid(DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_the_same_one_that_1_x_stored() {
        // Date.parse("2026-12-28T00:00:00Z") and ("2026-12-28T23:59:59Z")
        assert_eq!(start_of("2026-12-28"), Some(1_798_416_000_000));
        assert_eq!(due_on("2026-12-28"), Some(1_798_502_399_000));
        for at in [1_798_416_000_000, 1_798_502_399_000] {
            assert_eq!(day_of(at), "2026-12-28");
        }
        assert_eq!(start_of("1970-01-01"), Some(0));
    }

    #[test]
    fn every_day_comes_back_and_no_other_is_read() {
        for days in -800_000..800_000_i64 {
            let text = written(days);
            if text.len() == 10 && !text.starts_with('-') {
                assert_eq!(super::days(&text), Some(days), "{text}");
            }
        }
        for bad in [
            "",
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2026-1-1",
            "28.12.2026",
            "2026-12-2x",
        ] {
            assert_eq!(super::days(bad), None, "{bad}");
        }
        assert!(super::days("2028-02-29").is_some());
    }

    #[test]
    fn a_card_is_late_once_its_day_is_over() {
        let due = due_on("2026-12-28").unwrap();
        assert_eq!(days_left(due, due - 3_600_000), 0);
        assert_eq!(days_left(due, due + 1000), -1);
        assert_eq!(days_left(due, due - DAY), 1);
    }
}
