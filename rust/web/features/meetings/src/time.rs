//! Days and times as the reader's own clocks show them.
use aulora_api::meetings::Meeting;
use aulora_client_connections::day::{self, Date, MINUTE};
use js_sys::{Array, Intl::DateTimeFormat, Object, Reflect};

/// How far this browser's clocks are ahead of UTC at a moment.
pub fn offset(at: i64) -> i64 {
    let there = js_sys::Date::new(&(at as f64).into());
    -(there.get_timezone_offset() as i64) * MINUTE
}

/// The name of the time zone, such as `Europe/Berlin`.
pub fn zone() -> Option<String> {
    let format = DateTimeFormat::new(&Array::new(), &Object::new());
    let zone = Reflect::get(&format.resolved_options(), &"timeZone".into());
    zone.ok()?.as_string()
}

pub fn date(at: i64) -> Date {
    day::local(at, &offset).0
}

fn clock(at: i64) -> String {
    day::clock(day::local(at, &offset).1)
}

/// Such as "14:00 to 14:30". A meeting without a length has no end to tell.
pub fn times(meeting: &Meeting) -> String {
    let from = clock(meeting.starts_at);
    match meeting.duration_minutes {
        Some(_) => format!("{from} to {}", clock(meeting.ends_at)),
        None => format!("From {from}"),
    }
}

/// Such as "Tomorrow, 14:00".
pub fn moment(at: i64, now: i64) -> String {
    format!("{}, {}", date(at).near(date(now)), clock(at))
}
