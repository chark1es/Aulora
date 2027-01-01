//! The times of a series, as Google works them out. It is written on its own and not taken from
//! the server, so that a mistake there shows. It knows days and weeks, which the tests use.
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};
use serde_json::{Value, json};

/// Nobody in a test looks further.
const DAYS: i32 = 1500;

/// One time of a series: how its ID ends, when it would be, and until when.
#[derive(Clone, Debug)]
pub struct Time {
    pub mark: String,
    pub start: Value,
    pub end: Value,
    pub at: i64,
    pub until: i64,
}

fn moment(value: &Value) -> Timestamp {
    value["dateTime"].as_str().unwrap().parse().unwrap()
}

/// Google calls the time of an event like this, for whole days in UTC.
pub fn instant(value: &Value) -> Option<i64> {
    let at = match value["date"].as_str() {
        Some(date) => {
            let date: Date = date.parse().ok()?;
            date.in_tz("UTC").ok()?.timestamp()
        }
        None => value["dateTime"].as_str()?.parse().ok()?,
    };
    Some(at.as_millisecond())
}

fn weekday(name: &str) -> Weekday {
    match name {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        name => panic!("an ordinal or no day: {name}"),
    }
}

/// `20270119T090000Z` or `20270119`, as a moment.
fn stamp(text: &str, whole: bool) -> i64 {
    if whole {
        let date = Date::strptime("%Y%m%d", text).expect("a whole day has a date");
        return date.in_tz("UTC").unwrap().timestamp().as_millisecond();
    }
    let text = text.strip_suffix('Z').expect("a moment is in UTC");
    let local = DateTime::strptime("%Y%m%dT%H%M%S", text).unwrap();
    let there = local.to_zoned(TimeZone::UTC).unwrap();
    there.timestamp().as_millisecond()
}

/// What Google doesn't take. The reason is its own.
pub fn problem(event: &Value) -> Option<&'static str> {
    let lines = event["recurrence"].as_array()?;
    let whole = event["start"]["date"].is_string();
    if !whole && !(event["start"]["timeZone"].is_string() && event["end"]["timeZone"].is_string()) {
        return Some("timeZoneRequired");
    }
    for line in lines {
        let line = line.as_str()?;
        if line.starts_with("DTSTART") || line.starts_with("DTEND") {
            return Some("invalidRecurrence");
        }
        let Some(rule) = line.strip_prefix("RRULE:") else {
            continue;
        };
        let until = rule.split(';').find_map(|part| part.strip_prefix("UNTIL="));
        if until.is_some() && rule.contains("COUNT=") {
            return Some("invalidRecurrence");
        }
        if until.is_some_and(|until| whole == until.contains('T')) {
            return Some("invalidRecurrence");
        }
    }
    None
}

pub fn times(event: &Value) -> Vec<Time> {
    let Some(lines) = event["recurrence"].as_array() else {
        return vec![];
    };
    let whole = event["start"]["date"].is_string();
    let zone = event["start"]["timeZone"].as_str().unwrap_or("UTC");
    let tz = TimeZone::get(zone).unwrap();
    let length = instant(&event["end"]).unwrap() - instant(&event["start"]).unwrap();
    let first: DateTime = if whole {
        let date: Date = event["start"]["date"].as_str().unwrap().parse().unwrap();
        date.at(0, 0, 0, 0)
    } else {
        tz.to_datetime(moment(&event["start"]))
    };
    let begins = instant(&event["start"]).unwrap();
    let at = |local: DateTime| {
        // The first time says itself which of two equal hours it is in.
        if local == first {
            return begins;
        }
        let tz = if whole { TimeZone::UTC } else { tz.clone() };
        tz.to_timestamp(local).unwrap().as_millisecond()
    };
    let (mut found, mut gone) = (vec![at(first)], vec![]);
    for line in lines {
        let (head, values) = line.as_str().unwrap().split_once(':').unwrap();
        match head.split(';').next().unwrap() {
            "RRULE" => found.extend(ruled(values, first, whole, &at)),
            "RDATE" => found.extend(values.split(',').map(|one| stamp(one, whole))),
            "EXDATE" => gone.extend(values.split(',').map(|one| stamp(one, whole))),
            other => panic!("{other} isn't in these tests"),
        }
    }
    found.retain(|at| !gone.contains(at));
    found.sort_unstable();
    found.dedup();
    let time = |at: i64| {
        let moment = Timestamp::from_millisecond(at).unwrap();
        let there = |at: i64| {
            let at = Timestamp::from_millisecond(at).unwrap();
            if whole {
                json!({"date": TimeZone::UTC.to_datetime(at).date().to_string()})
            } else {
                json!({"dateTime": at.to_string(), "timeZone": zone})
            }
        };
        let form = if whole { "%Y%m%d" } else { "%Y%m%dT%H%M%SZ" };
        Time {
            mark: moment.strftime(form).to_string(),
            start: there(at),
            end: there(at + length),
            at,
            until: at + length,
        }
    };
    found.into_iter().map(time).collect()
}

fn ruled(rule: &str, first: DateTime, whole: bool, at: &dyn Fn(DateTime) -> i64) -> Vec<i64> {
    let (mut weekly, mut interval, mut most, mut until) = (false, 1, usize::MAX, i64::MAX);
    let mut days = vec![first.weekday()];
    let mut week = Weekday::Monday;
    for part in rule.split(';') {
        let (name, value) = part.split_once('=').unwrap();
        match name {
            "FREQ" => {
                assert!(["DAILY", "WEEKLY"].contains(&value), "{value}");
                weekly = value == "WEEKLY";
            }
            "INTERVAL" => interval = value.parse().unwrap(),
            "COUNT" => most = value.parse().unwrap(),
            "UNTIL" => until = stamp(value, whole),
            "BYDAY" => days = value.split(',').map(weekday).collect(),
            "WKST" => week = weekday(value),
            other => panic!("{other} isn't in these tests"),
        }
    }
    let back = i32::from(week.until(first.weekday()));
    let on = |day: i32| {
        let date = first.checked_add(day.days()).unwrap();
        let fits = if weekly {
            days.contains(&date.weekday()) && (day + back) / 7 % interval == 0
        } else {
            day % interval == 0
        };
        fits.then(|| at(date))
    };
    (0..DAYS)
        .filter_map(on)
        .take(most)
        .take_while(|at| *at <= until)
        .collect()
}
