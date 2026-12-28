//! A number of a workbook as the day and the time that it stands for.
//!
//! A cell keeps days since the beginning of 1900 or of 1904, with the time as a part of a day.
//! Only its format says that a number is one. Names are English, and what stands between the
//! parts is that of the format.

/// Say this with a number that isn't shown as a day, see [`Moment::Early`].
pub const EARLY: &str =
    "This is a date before March 1900. Programs differ on those, so its number is shown.";

const DAY: i64 = 86_400_000;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moment {
    Shown(String),
    /// Excel has a 29 February 1900, which never was, and others don't.
    Early,
}

/// A part of a format. The numbers are how many letters it has.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Year(usize),
    Month(usize),
    Day(usize),
    Hour(usize),
    Minute(usize),
    Second(usize),
    /// Digits after the seconds.
    Fraction(usize),
    /// `AM/PM`, or only its first letter.
    Half(bool),
    /// All of them since the beginning, such as 30 hours.
    Hours(usize),
    Minutes(usize),
    Seconds(usize),
}

/// The parts of the first section of a format, which is the one for a number that isn't
/// negative. `None` if it isn't one of a date or a time, or has something else in it.
fn pieces(format: &str) -> Option<Vec<Piece>> {
    let letters: Vec<char> = format.chars().collect();
    let mut all: Vec<Piece> = vec![];
    let text = |all: &mut Vec<Piece>, letter: char| match all.last_mut() {
        Some(Piece::Text(text)) => text.push(letter),
        _ => all.push(Piece::Text(letter.into())),
    };
    let mut at = 0;
    while let Some(&letter) = letters.get(at) {
        let small = letter.to_ascii_lowercase();
        let rest = &letters[at..];
        let count = |same: char| {
            let same = |own: &&char| own.to_ascii_lowercase() == same;
            rest.iter().take_while(same).count()
        };
        at += match small {
            ';' => break,
            '"' => {
                let inside = rest[1..].iter().take_while(|own| **own != '"');
                let inside: Vec<char> = inside.copied().collect();
                for own in &inside {
                    text(&mut all, *own);
                }
                inside.len() + 2
            }
            '\\' => {
                if let Some(next) = rest.get(1) {
                    text(&mut all, *next);
                }
                2
            }
            // As wide as the next letter.
            '_' => {
                text(&mut all, ' ');
                2
            }
            // The next letter fills the cell.
            '*' => 2,
            '[' => {
                let end = rest.iter().position(|own| *own == ']')?;
                let inside: String = rest[1..end].iter().collect::<String>().to_lowercase();
                let only = |own: char| !inside.is_empty() && inside.chars().all(|it| it == own);
                let long = inside.len();
                if only('h') {
                    all.push(Piece::Hours(long));
                } else if only('m') {
                    all.push(Piece::Minutes(long));
                } else if only('s') {
                    all.push(Piece::Seconds(long));
                } else if inside.starts_with(['<', '>', '=']) {
                    // Another section can be the right one.
                    return None;
                }
                // Otherwise it is a color or a language.
                end + 1
            }
            'y' | 'm' | 'd' | 'h' | 's' => {
                let long = count(small);
                all.push(match small {
                    'y' => Piece::Year(long),
                    'm' => Piece::Month(long),
                    'd' => Piece::Day(long),
                    'h' => Piece::Hour(long),
                    _ => Piece::Second(long),
                });
                long
            }
            'a' => {
                let next: String = rest.iter().take(5).collect::<String>().to_lowercase();
                let long = match next.as_str() {
                    "am/pm" => 5,
                    next if next.starts_with("a/p") => 3,
                    _ => return None,
                };
                all.push(Piece::Half(long == 3));
                long
            }
            '.' if matches!(all.last(), Some(Piece::Second(_) | Piece::Seconds(_)))
                && rest.get(1) == Some(&'0') =>
            {
                let digits = rest[1..].iter().take_while(|own| **own == '0').count();
                all.push(Piece::Fraction(digits));
                digits + 1
            }
            // Digits, a text, and years by the reign of an emperor.
            '0' | '#' | '?' | '%' | '@' | 'e' | 'g' | 'b' => return None,
            _ => {
                text(&mut all, letter);
                1
            }
        };
    }
    minutes(&mut all);
    let is_one = |piece: &Piece| !matches!(piece, Piece::Text(_));
    all.iter().any(is_one).then_some(all)
}

/// The same letter means months and minutes. It is minutes behind hours and before seconds.
fn minutes(all: &mut [Piece]) {
    let is_part = |piece: &&Piece| !matches!(piece, Piece::Text(_));
    for at in 0..all.len() {
        let Piece::Month(long @ 1..=2) = all[at] else {
            continue;
        };
        let before = all[..at].iter().rev().find(is_part);
        let after = all[at + 1..].iter().find(is_part);
        if matches!(before, Some(Piece::Hour(_) | Piece::Hours(_)))
            || matches!(after, Some(Piece::Second(_) | Piece::Seconds(_)))
        {
            all[at] = Piece::Minute(long);
        }
    }
}

/// Year, month and day of a day that is counted from 1970.
fn date(days: i64) -> (i64, usize, i64) {
    let from = days + 719_468;
    let era = from.div_euclid(146_097);
    let of_era = from.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    // From March on, so that a leap day is the last one.
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let year = year + era * 400 + i64::from(month >= 10);
    (year, (month as usize + 2) % 12 + 1, day)
}

/// Whether a format shows a day or a time.
pub fn is_moment(format: &str) -> bool {
    pieces(format).is_some()
}

/// What a number is shown as, if its format says that it is a date or a time. `from_1904` is
/// that of the [`Workbook`](aulora_api::documents::Workbook).
pub fn moment(number: f64, format: &str, from_1904: bool) -> Option<Moment> {
    let pieces = pieces(format)?;
    // Day nought from 1970 on, and the number after the last day of the year 9999.
    let (start, end) = if from_1904 {
        (-24_107, 2_957_004.)
    } else {
        (-25_569, 2_958_466.)
    };
    if !(0. ..end).contains(&number) {
        return None;
    }
    let is_day = |piece: &Piece| matches!(piece, Piece::Year(_) | Piece::Month(_) | Piece::Day(_));
    if !from_1904 && number < 61. && pieces.iter().any(is_day) {
        return Some(Moment::Early);
    }
    let mut time = (number * DAY as f64).round() as i64;
    // Seconds are rounded to what is shown of them. Without seconds, a minute isn't over early.
    let second = |piece: &Piece| matches!(piece, Piece::Second(_) | Piece::Seconds(_));
    let digits = pieces.iter().find_map(|piece| match piece {
        Piece::Fraction(digits) => Some(*digits),
        _ => None,
    });
    if pieces.iter().any(second) {
        let step = match digits {
            None => 1000,
            Some(1) => 100,
            Some(2) => 10,
            Some(_) => 1,
        };
        time = (time + step / 2) / step * step;
    }
    let (days, rest) = (time / DAY, time % DAY);
    let (year, month, day) = date(days + start);
    let hour = rest / 3_600_000;
    let halves = pieces.iter().any(|piece| matches!(piece, Piece::Half(_)));
    let mut shown = String::new();
    for piece in &pieces {
        let padded = |value: i64, long: usize| format!("{value:0long$}");
        // As many letters as a name may have.
        let name = |name: &str, long: usize| match long {
            3 => name[..3].to_owned(),
            5 => name[..1].to_owned(),
            _ => name.to_owned(),
        };
        shown.push_str(&match piece {
            Piece::Text(text) => text.clone(),
            Piece::Year(..=2) => padded(year % 100, 2),
            Piece::Year(_) => padded(year, 4),
            Piece::Month(long @ ..=2) => padded(month as i64, *long),
            Piece::Month(long) => name(MONTHS[month - 1], *long),
            Piece::Day(long @ ..=2) => padded(day, *long),
            Piece::Day(long) => {
                // The first day of 1970 was a Thursday.
                let weekday = (days + start + 4).rem_euclid(7);
                name(WEEKDAYS[weekday as usize], (*long).min(4))
            }
            Piece::Hour(long) if halves => padded((hour + 11) % 12 + 1, (*long).min(2)),
            Piece::Hour(long) => padded(hour, (*long).min(2)),
            Piece::Minute(long) => padded(rest / 60_000 % 60, *long),
            Piece::Second(long) => padded(rest / 1000 % 60, (*long).min(2)),
            Piece::Fraction(digits) => {
                let mut all = format!("{:03}", rest % 1000);
                while all.len() < *digits {
                    all.push('0');
                }
                format!(".{}", &all[..*digits])
            }
            Piece::Half(short) => {
                let half = if hour < 12 { "AM" } else { "PM" };
                half[..if *short { 1 } else { 2 }].to_owned()
            }
            Piece::Hours(long) => padded(time / 3_600_000, *long),
            Piece::Minutes(long) => padded(time / 60_000, *long),
            Piece::Seconds(long) => padded(time / 1000, *long),
        });
    }
    Some(Moment::Shown(shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(number: f64, format: &str) -> Option<String> {
        match moment(number, format, false)? {
            Moment::Shown(text) => Some(text),
            Moment::Early => Some("early".into()),
        }
    }

    #[test]
    fn a_day_is_the_same_in_both_ways_of_counting() {
        for (since_1900, since_1904, day) in [
            (1_462., 0., "1904-01-01 Friday"),
            (36_585., 35_123., "2000-02-29 Tuesday"),
            (46_384., 44_922., "2026-12-28 Monday"),
            (2_958_465., 2_957_003., "9999-12-31 Friday"),
        ] {
            let format = "yyyy-mm-dd dddd";
            let expected = Some(Moment::Shown(day.into()));
            assert_eq!(moment(since_1900, format, false), expected);
            assert_eq!(moment(since_1904, format, true), expected);
        }
    }

    #[test]
    fn a_date_that_programs_differ_on_is_not_told() {
        assert_eq!(shown(61., "yyyy-mm-dd").unwrap(), "1900-03-01");
        for number in [0., 1., 59., 60., 60.9] {
            assert_eq!(shown(number, "yyyy-mm-dd").unwrap(), "early");
        }
        // A time says nothing about the day.
        assert_eq!(shown(0.5, "hh:mm").unwrap(), "12:00");
        let second = Some(Moment::Shown("2".into()));
        assert_eq!(moment(1., "d", true), second);
        for number in [-1., 2_958_466., f64::NAN, f64::INFINITY] {
            assert_eq!(shown(number, "yyyy-mm-dd"), None);
        }
    }

    #[test]
    fn a_format_is_followed_part_by_part() {
        // 28 December 2026, five past four and nine seconds in the afternoon.
        let number = 46_384. + (16. * 3600. + 5. * 60. + 9.) / 86_400.;
        for (format, expected) in [
            ("d.m.yy", "28.12.26"),
            ("DD/MM/YYYY", "28/12/2026"),
            ("d-mmm-yy", "28-Dec-26"),
            ("mmmm d, yyyy", "December 28, 2026"),
            ("ddd mmmmm", "Mon D"),
            ("yyyy-mm-dd hh:mm:ss", "2026-12-28 16:05:09"),
            ("h:mm AM/PM", "4:05 PM"),
            ("h:mm:ss a/p", "4:05:09 P"),
            ("mm:ss.0", "05:09.0"),
            ("yyyy\\-mm\\-dd;@", "2026-12-28"),
            ("[$-409]d\\ mmm;[Red]General", "28 Dec"),
            ("[Blue]yyyy\"y\" m\"m\"", "2026y 12m"),
            ("yyyy_)", "2026 "),
        ] {
            assert_eq!(shown(number, format).as_deref(), Some(expected), "{format}");
        }
    }

    #[test]
    fn minutes_and_months_are_told_apart() {
        let number = 46_384. + (5. * 60. + 7.) / 86_400.;
        assert_eq!(shown(number, "m/d h:m").unwrap(), "12/28 0:5");
        assert_eq!(shown(number, "mm:ss").unwrap(), "05:07");
        assert_eq!(shown(number, "ss mm").unwrap(), "07 12");
        assert_eq!(shown(number, "hh mm mm").unwrap(), "00 05 12");
    }

    #[test]
    fn a_duration_goes_on_after_a_day() {
        let number = 1.25 + 90. / 86_400.;
        assert_eq!(shown(number, "[h]:mm:ss").unwrap(), "30:01:30");
        assert_eq!(shown(number, "[mm]:ss").unwrap(), "1801:30");
        assert_eq!(shown(number, "[ss]").unwrap(), "108090");
    }

    #[test]
    fn seconds_are_rounded_and_minutes_are_not() {
        let last = 46_384. + 86_399.6 / 86_400.;
        assert_eq!(shown(last, "yyyy-mm-dd").unwrap(), "2026-12-28");
        assert_eq!(shown(last, "d h:mm").unwrap(), "28 23:59");
        assert_eq!(shown(last, "d h:mm:ss").unwrap(), "29 0:00:00");
        assert_eq!(shown(last, "d h:mm:ss.00").unwrap(), "28 23:59:59.60");
        // A third of a day has no end as a number, and is still eight o'clock.
        assert_eq!(shown(1. / 3., "h:mm").unwrap(), "8:00");
    }

    #[test]
    fn other_formats_stay_numbers() {
        for format in [
            "General",
            "0.00",
            "#,##0.00 \"kr\"",
            "0%",
            "0.00E+00",
            "# ?/?",
            "@",
            "",
            "\"day\"",
            "[Red]0.0",
            "[>100]yyyy;0",
            "0 \"days\"",
            "ge.m.d",
        ] {
            assert_eq!(shown(46_384., format), None, "{format}");
        }
    }
}
