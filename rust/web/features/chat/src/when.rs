//! Times in the reader's language and time zone.
use js_sys::{Date, Object, Reflect};

fn date(at: i64) -> Date {
    Date::new(&(at as f64).into())
}

fn written(at: i64, options: &[(&str, &str)]) -> String {
    let wanted = Object::new();
    for (name, value) in options {
        let _ = Reflect::set(&wanted, &(*name).into(), &(*value).into());
    }
    String::from(date(at).to_locale_string("default", &wanted.into()))
}

pub fn now() -> i64 {
    Date::now() as i64
}

pub fn time(at: i64) -> String {
    written(at, &[("hour", "2-digit"), ("minute", "2-digit")])
}

pub fn day(at: i64) -> String {
    let options = [
        ("weekday", "long"),
        ("day", "numeric"),
        ("month", "long"),
        ("year", "numeric"),
    ];
    written(at, &options)
}

/// For a list where any day can stand next to any other.
pub fn short(at: i64) -> String {
    let options = [
        ("day", "numeric"),
        ("month", "short"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
    ];
    written(at, &options)
}

pub fn same_day(one: i64, other: i64) -> bool {
    let day = |at| {
        let date = date(at);
        (date.get_full_year(), date.get_month(), date.get_date())
    };
    day(one) == day(other)
}

/// For `<time datetime>`.
pub fn iso(at: i64) -> String {
    // An impossible time throws here instead of saying so.
    if date(at).get_time().is_nan() {
        return String::new();
    }
    String::from(date(at).to_iso_string())
}
