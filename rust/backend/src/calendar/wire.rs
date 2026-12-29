//! Google's events as Aulora keeps them.
use crate::Result;
use aulora_api::{
    Id,
    calendar::{Answer, Draft, Guest, MAX_NOTE, When},
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Names the Aulora meeting in the private properties of its copy.
pub(super) const MEETING: &str = "auloraMeeting";
const MAX_GUESTS: usize = 200;

/// What people read of an event. It is stored sealed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stored {
    pub title: Option<String>,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start: When,
    pub end: When,
    /// RRULE, RDATE and EXDATE lines.
    pub recurrence: Vec<String>,
    pub url: Option<String>,
    pub guests: Vec<Guest>,
    pub tentative: bool,
    pub private: bool,
    /// The person or this calendar organizes it.
    pub own: bool,
    pub guests_can_modify: bool,
    pub locked: bool,
    /// An ordinary event, and not a birthday, a focus time or the like.
    pub ordinary: bool,
    pub meeting: Option<Id>,
}

/// One entry of Google's list.
pub(super) enum Entry {
    /// It was deleted, with all its times if it was a series.
    Gone(String),
    /// One time of a series doesn't happen. Kept as long as the series.
    Cancelled {
        id: String,
        series: String,
        original_at: i64,
        version: String,
    },
    Event(Box<Found>),
}

pub(super) struct Found {
    pub id: String,
    pub version: String,
    pub series: Option<String>,
    pub original_at: Option<i64>,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stored: Stored,
}

/// A zone by its IANA name. An unknown one counts as UTC, so that an event
/// with a strange zone still shows. Its moment is right either way.
pub(super) fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

/// The start of a day in this zone.
pub(super) fn midnight(date: Date, zone: &TimeZone) -> Option<i64> {
    let day = date.to_zoned(zone.clone()).ok()?;
    Some(day.timestamp().as_millisecond())
}

/// When it is, in milliseconds. Days begin at midnight in the calendar's zone.
pub(super) fn instant(when: &When, calendar: &TimeZone) -> Option<i64> {
    match when {
        When::Day { date } => midnight(date.parse().ok()?, calendar),
        When::Time { at, .. } => Some(*at),
    }
}

/// `{"date"}` or `{"dateTime", "timeZone"}`. `fallback` is the calendar's zone.
pub(super) fn when(value: &Value, fallback: &str) -> Option<When> {
    if let Some(date) = value["date"].as_str() {
        date.parse::<Date>().ok()?;
        return Some(When::Day { date: date.into() });
    }
    let at: Timestamp = value["dateTime"].as_str()?.parse().ok()?;
    Some(When::Time {
        at: at.as_millisecond(),
        zone: value["timeZone"].as_str().unwrap_or(fallback).to_owned(),
    })
}

fn guest(value: &Value) -> Option<Guest> {
    Some(Guest {
        email: value["email"].as_str()?.to_owned(),
        name: value["displayName"].as_str().map(str::to_owned),
        answer: match value["responseStatus"].as_str() {
            Some("declined") => Answer::Declined,
            Some("tentative") => Answer::Tentative,
            Some("accepted") => Answer::Accepted,
            _ => Answer::NeedsAction,
        },
        note: value["comment"]
            .as_str()
            .filter(|note| !note.trim().is_empty())
            .map(|note| note.chars().take(MAX_NOTE).collect()),
        own: value["self"] == true,
        organizer: value["organizer"] == true,
    })
}

/// The first ones, and always the person themselves, who can answer.
fn guests(value: &Value) -> Vec<Guest> {
    let all = value["attendees"].as_array().into_iter().flatten();
    let mut all = all.filter_map(guest);
    let mut found: Vec<Guest> = all.by_ref().take(MAX_GUESTS).collect();
    if let Some(own) = all.find(|guest| guest.own) {
        found.pop();
        found.push(own);
    }
    found
}

/// `None` for something that isn't an event as documented.
pub(super) fn entry(value: &Value, calendar_zone: &str) -> Option<Entry> {
    let id = value["id"].as_str()?.to_owned();
    let zone = zone(calendar_zone);
    let series = value["recurringEventId"].as_str().map(str::to_owned);
    let original_at = when(&value["originalStartTime"], calendar_zone)
        .and_then(|original| instant(&original, &zone));
    let version = value["etag"].as_str().unwrap_or_default().to_owned();
    if value["status"] == "cancelled" {
        return Some(match (series, original_at) {
            (Some(series), Some(original_at)) => Entry::Cancelled {
                id,
                series,
                original_at,
                version,
            },
            _ => Entry::Gone(id),
        });
    }
    let start = when(&value["start"], calendar_zone)?;
    let end = when(&value["end"], calendar_zone)?;
    let text = |name: &str| value[name].as_str().map(str::to_owned);
    let lines = value["recurrence"].as_array().into_iter().flatten();
    let meeting = value["extendedProperties"]["private"][MEETING].as_str();
    let stored = Stored {
        title: text("summary"),
        description: text("description"),
        location: text("location"),
        recurrence: lines
            .filter_map(|line| line.as_str().map(str::to_owned))
            .collect(),
        url: text("htmlLink").filter(|url| {
            url.starts_with("https://www.google.com/")
                || url.starts_with("https://calendar.google.com/")
        }),
        guests: guests(value),
        tentative: value["status"] == "tentative",
        private: matches!(
            value["visibility"].as_str(),
            Some("private" | "confidential")
        ),
        own: value["organizer"]["self"] == true,
        guests_can_modify: value["guestsCanModify"] == true,
        locked: value["locked"] == true,
        ordinary: matches!(value["eventType"].as_str(), None | Some("default")),
        meeting: meeting.and_then(Id::new),
        start,
        end,
    };
    let starts_at = instant(&stored.start, &zone)?;
    Some(Entry::Event(Box::new(Found {
        id,
        version,
        series,
        original_at,
        starts_at,
        ends_at: instant(&stored.end, &zone)?.max(starts_at),
        stored,
    })))
}

pub(super) fn moment(when: &When, patch: bool) -> Result<Value> {
    let mut value = match when {
        When::Day { date } => json!({"date": date}),
        When::Time { at, zone } => {
            let at = Timestamp::from_millisecond(*at).map_err(anyhow::Error::from)?;
            json!({"dateTime": at.to_string(), "timeZone": zone})
        }
    };
    if patch {
        // A patch keeps what it doesn't name, and both forms at once are refused.
        for name in ["date", "dateTime", "timeZone"] {
            if value.get(name).is_none() {
                value[name] = Value::Null;
            }
        }
    }
    Ok(value)
}

/// What Aulora writes of an event.
pub(super) fn body(draft: &Draft, patch: bool) -> Result<Value> {
    Ok(json!({
        "summary": draft.title,
        "description": draft.description,
        "location": draft.location,
        "start": moment(&draft.start, patch)?,
        "end": moment(&draft.end, patch)?,
    }))
}

/// Whether both are the same moment or day.
pub(super) fn same_time(a: &When, b: &When) -> bool {
    match (a, b) {
        (When::Day { date: a }, When::Day { date: b }) => a == b,
        // Google keeps whole seconds.
        (When::Time { at: a, .. }, When::Time { at: b, .. }) => a / 1000 == b / 1000,
        _ => false,
    }
}

impl Stored {
    /// Whether it already is as someone wanted it.
    pub(super) fn is(&self, draft: &Draft) -> bool {
        let same = |have: &Option<String>, want: &str| have.as_deref().unwrap_or_default() == want;
        same(&self.title, &draft.title)
            && same(&self.description, &draft.description)
            && same(&self.location, &draft.location)
            && same_time(&self.start, &draft.start)
            && same_time(&self.end, &draft.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(value: Value) -> Found {
        match entry(&value, "Europe/Berlin") {
            Some(Entry::Event(found)) => *found,
            _ => panic!("no event: {value}"),
        }
    }

    #[test]
    fn a_day_begins_in_the_zone_of_the_calendar() {
        let day = found(json!({"id": "a", "etag": "\"1\"", "status": "confirmed",
            "start": {"date": "2027-07-01"}, "end": {"date": "2027-07-02"}}));
        // Midnight in Berlin is 22:00 the day before in UTC.
        let midnight: Timestamp = "2027-06-30T22:00:00Z".parse().unwrap();
        assert_eq!(day.starts_at, midnight.as_millisecond());
        assert_eq!(day.ends_at - day.starts_at, 24 * 60 * 60 * 1000);
    }

    #[test]
    fn a_moment_keeps_the_zone_that_it_was_planned_in() {
        let one = found(json!({"id": "a", "status": "tentative",
            "start": {"dateTime": "2027-07-01T10:00:00-07:00", "timeZone": "America/Los_Angeles"},
            "end": {"dateTime": "2027-07-01T17:30:00Z"}}));
        let When::Time { at, zone } = &one.stored.start else {
            panic!("no time");
        };
        let expected: Timestamp = "2027-07-01T17:00:00Z".parse().unwrap();
        assert_eq!(
            (*at, zone.as_str()),
            (expected.as_millisecond(), "America/Los_Angeles")
        );
        assert!(matches!(&one.stored.end, When::Time { zone, .. } if zone == "Europe/Berlin"));
        assert!(one.stored.tentative);
    }

    #[test]
    fn deleted_events_and_cancelled_times_are_told_apart() {
        let gone = entry(&json!({"id": "a", "status": "cancelled"}), "UTC");
        assert!(matches!(gone, Some(Entry::Gone(id)) if id == "a"));
        let one = json!({"id": "a_1", "status": "cancelled", "recurringEventId": "a",
            "originalStartTime": {"dateTime": "2027-07-01T10:00:00Z"}});
        let one = entry(&one, "UTC");
        assert!(matches!(one, Some(Entry::Cancelled { series, .. }) if series == "a"));
        assert!(entry(&json!({"id": "a", "status": "confirmed"}), "UTC").is_none());
    }

    #[test]
    fn a_patch_clears_the_other_form_of_time() {
        let draft = Draft {
            title: "Plan".into(),
            description: String::new(),
            location: String::new(),
            start: When::Day {
                date: "2027-07-01".into(),
            },
            end: When::Day {
                date: "2027-07-02".into(),
            },
        };
        let start = &body(&draft, true).unwrap()["start"];
        assert_eq!(
            *start,
            json!({"date": "2027-07-01", "dateTime": null, "timeZone": null})
        );
        let start = &body(&draft, false).unwrap()["start"];
        assert_eq!(*start, json!({"date": "2027-07-01"}));
        let event = json!({"id": "a", "summary": "Plan",
            "start": {"date": "2027-07-01"}, "end": {"date": "2027-07-02"}});
        assert!(found(event.clone()).stored.is(&draft));
        let mut other = event;
        other["summary"] = "Plans".into();
        assert!(!found(other).stored.is(&draft));
    }
}
