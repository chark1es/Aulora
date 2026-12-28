//! Reads the answers that say with `type` what they are. The code that serde writes
//! for those keeps everything once more in between, and with a whole call inside
//! that is a large part of what a page loads for calls.
use aulora_api::{
    calls::{Entry, Granted},
    meetings::{Asked, MeetingEntry},
};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// What is under this name. Whatever isn't there is `None`, if it may be.
fn part<T: DeserializeOwned>(answer: &Value, name: &str) -> Option<T> {
    T::deserialize(answer.get(name).unwrap_or(&Value::Null)).ok()
}

/// What came of `calls.start` or `calls.join`. `None` if it can't be read.
#[must_use]
pub fn entry(answer: &Value) -> Option<Entry> {
    Some(match answer.get("type")?.as_str()? {
        "joined" => Entry::Joined {
            call: Box::new(part(answer, "call")?),
            generation: part(answer, "generation")?,
            created: part(answer, "created")?,
        },
        "elsewhere" => Entry::Elsewhere {
            call: part(answer, "call")?,
            channel: part(answer, "channel")?,
        },
        "full" => Entry::Full,
        "ended" => Entry::Ended,
        "off" => Entry::Off,
        _ => return None,
    })
}

/// What came of `meetings.join`. `None` if it can't be read.
#[must_use]
pub fn meeting_entry(answer: &Value) -> Option<MeetingEntry> {
    Some(match answer.get("type")?.as_str()? {
        "entered" => MeetingEntry::Entered {
            entry: entry(answer.get("entry")?)?,
        },
        "notOpen" => MeetingEntry::NotOpen {
            opens_at: part(answer, "opensAt")?,
        },
        "mustAsk" => MeetingEntry::MustAsk,
        "inUse" => MeetingEntry::InUse {
            claim: part(answer, "claim")?,
            count: part(answer, "count")?,
            people: part(answer, "people")?,
        },
        "occupied" => MeetingEntry::Occupied,
        "ended" => MeetingEntry::Ended,
        _ => return None,
    })
}

/// What came of `meetings.ask`. `None` if it can't be read.
#[must_use]
pub fn asked(answer: &Value) -> Option<Asked> {
    Some(match answer.get("type")?.as_str()? {
        "join" => Asked::Join,
        "waiting" => Asked::Waiting {
            waiting: part(answer, "waiting")?,
        },
        "declined" => Asked::Declined {
            retry_at: part(answer, "retryAt")?,
        },
        _ => return None,
    })
}

/// What came of `calls.grant`. `None` if it can't be read.
#[must_use]
pub fn granted(answer: &Value) -> Option<Granted> {
    Some(match answer.get("type")?.as_str()? {
        "grant" => Granted::Grant {
            grant: part(answer, "grant")?,
        },
        "taken" => Granted::Taken,
        "gone" => Granted::Gone,
        "off" => Granted::Off,
        _ => return None,
    })
}
