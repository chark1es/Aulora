//! Dates as Excel counts them: days since the last of 1899, with a 29 February
//! 1900 that never was. Programs differ on dates before March 1900.

use super::engine::{Engine, Given, Out, unknown};
use super::value::{Fault, Operand, Value};

/// Days from 1 January 1970, in the calendar used today.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(days: i64) -> (i64, i64, i64) {
    let from = days + 719_468;
    let era = from.div_euclid(146_097);
    let of_era = from.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// What day nought is, from 1970.
const START: i64 = -25_569;
const LAST: f64 = 2_958_465.0;
const EARLY: &str = "programs differ on dates before March 1900";

fn read(serial: f64) -> Out<(i64, i64, i64)> {
    if !(0.0..LAST + 1.0).contains(&serial) {
        return Err(Fault::Num.into());
    }
    if serial < 61.0 {
        return unknown(EARLY);
    }
    Ok(date(serial.floor() as i64 + START))
}

fn serial(days: i64) -> Out<f64> {
    let found = (days - START) as f64;
    if found > LAST || found < 0.0 {
        return Err(Fault::Num.into());
    }
    if found < 61.0 {
        return unknown(EARLY);
    }
    Ok(found)
}

/// A day some months on, or that month's last.
fn moved(from: f64, months: f64, last: bool) -> Out<f64> {
    let (year, month, day) = read(from)?;
    if months.abs() > 120_000.0 {
        return Err(Fault::Num.into());
    }
    let all = year * 12 + month - 1 + months.trunc() as i64;
    let first = |all: i64| days(all.div_euclid(12), all.rem_euclid(12) + 1, 1);
    let length = first(all + 1) - first(all);
    let day = if last { length } else { day.min(length) };
    serial(first(all) + day - 1)
}

/// Hours, minutes and seconds of the part of a day, to the nearest second.
fn time(serial: f64) -> Out<(i64, i64, i64)> {
    if serial < 0.0 {
        return Err(Fault::Num.into());
    }
    let exact = serial.fract() * 86_400.0;
    let seconds = exact.round();
    if (exact - seconds).abs() > 1e-3 {
        return unknown("programs round parts of a second differently");
    }
    let seconds = seconds as i64 % 86_400;
    Ok((seconds / 3600, seconds / 60 % 60, seconds % 60))
}

pub(crate) fn call(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    let known = [
        "DATE", "YEAR", "MONTH", "DAY", "WEEKDAY", "EDATE", "EOMONTH", "DAYS", "HOUR", "MINUTE",
        "SECOND", "TIME",
    ];
    if !known.contains(&name) {
        return Ok(None);
    }
    if engine.old_dates {
        return unknown("the workbook counts dates from 1904");
    }
    let mut n = |at: usize| given.number(engine, at);
    let number = match name {
        "DATE" => {
            let (year, month, day) = (n(0)?.trunc(), n(1)?.trunc(), n(2)?.trunc());
            if !(1900.0..=9999.0).contains(&year) {
                return unknown("programs differ on years before 1900");
            }
            if month.abs() > 120_000.0 || day.abs() > 4e6 {
                return Err(Fault::Num.into());
            }
            let all = year as i64 * 12 + month as i64 - 1;
            serial(days(all.div_euclid(12), all.rem_euclid(12) + 1, 1) + day as i64 - 1)?
        }
        "YEAR" => read(n(0)?)?.0 as f64,
        "MONTH" => read(n(0)?)?.1 as f64,
        "DAY" => read(n(0)?)?.2 as f64,
        "WEEKDAY" => {
            let serial = n(0)?;
            read(serial)?;
            let sunday = (serial.floor() as i64 - 1).rem_euclid(7);
            match given.number_or(engine, 1, 1.0)?.trunc() as i64 {
                1 => sunday as f64 + 1.0,
                2 => (sunday + 6).rem_euclid(7) as f64 + 1.0,
                3 => (sunday + 6).rem_euclid(7) as f64,
                _ => return unknown("programs differ on that way of counting weekdays"),
            }
        }
        "EDATE" => moved(n(0)?, n(1)?, false)?,
        "EOMONTH" => moved(n(0)?, n(1)?, true)?,
        "DAYS" => {
            let (end, start) = (n(0)?, n(1)?);
            end.floor() - start.floor()
        }
        "HOUR" => time(n(0)?)?.0 as f64,
        "MINUTE" => time(n(0)?)?.1 as f64,
        "SECOND" => time(n(0)?)?.2 as f64,
        _ => {
            let (hours, minutes, seconds) = (n(0)?.trunc(), n(1)?.trunc(), n(2)?.trunc());
            let all = hours * 3600.0 + minutes * 60.0 + seconds;
            if !(0.0..32_768.0 * 3600.0).contains(&all) {
                return Err(Fault::Num.into());
            }
            (all % 86_400.0) / 86_400.0
        }
    };
    Ok(Some(Operand::One(Value::of(number))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_counted_both_ways() {
        for (serial, day) in [
            (61, (1900, 3, 1)),
            (25_569, (1970, 1, 1)),
            (36_585, (2000, 2, 29)),
            (46_384, (2026, 12, 28)),
            (2_958_465, (9999, 12, 31)),
        ] {
            assert_eq!(date(serial + START), day);
            assert_eq!(days(day.0, day.1, day.2) - START, serial);
        }
        for number in (-800_000..3_000_000).step_by(97) {
            let (year, month, day) = date(number);
            assert_eq!(days(year, month, day), number);
        }
    }
}
