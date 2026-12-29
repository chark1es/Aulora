//! What a change was planned on. A change only touches what is still like this at Google, or
//! already as somebody wanted it. Between the plan and its delivery anybody can change it there.
use super::wire::{Stored, same_time};
use aulora_api::calendar::When;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Names the change that was made last, in the private properties of an event. So a change whose
/// answer got lost isn't mistaken for the same one by somebody else.
const WRITE: &str = "auloraWrite";

/// Adds the name of this change to what is sent.
pub(super) fn sign(value: &mut Value, write: &str) {
    value["extendedProperties"] = json!({"private": {WRITE: write}});
}

pub(super) fn is_signed(event: &Value, write: &str) -> bool {
    event["extendedProperties"]["private"][WRITE] == write
}

/// What people can lose if it is written over.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Seen {
    title: String,
    description: String,
    location: String,
    start: When,
    end: When,
    guests: BTreeSet<String>,
}

fn words(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

impl Seen {
    /// One time of a series that nobody has changed says what the series says.
    pub fn at(stored: &Stored, (start, end): (When, When)) -> Self {
        Self {
            title: words(&stored.title).to_owned(),
            description: words(&stored.description).to_owned(),
            location: words(&stored.location).to_owned(),
            start,
            end,
            guests: guests(stored),
        }
    }

    pub fn is(&self, now: &Stored) -> bool {
        words(&now.title) == self.title
            && words(&now.description) == self.description
            && words(&now.location) == self.location
            && same_time(&now.start, &self.start)
            && same_time(&now.end, &self.end)
            && guests(now) == self.guests
    }
}

/// Whether one time of a series says in everything what the series says, except for when it is. So
/// nobody has changed it on its own, also not its color or an answer.
pub(super) fn is_usual(one: &Value, series: &Value) -> bool {
    const SAID: [&str; 12] = [
        "status",
        "summary",
        "description",
        "location",
        "colorId",
        "visibility",
        "transparency",
        "reminders",
        "attachments",
        "guestsCanModify",
        "guestsCanInviteOthers",
        "guestsCanSeeOtherGuests",
    ];
    let guests = |event: &Value| -> BTreeSet<String> {
        let all = event["attendees"].as_array().into_iter().flatten();
        let said = all.map(|guest| {
            let parts = ["email", "responseStatus", "comment", "optional"];
            parts.map(|part| guest[part].to_string()).join(" ")
        });
        said.collect()
    };
    let room = |event: &Value| event["conferenceData"]["conferenceId"].clone();
    SAID.iter().all(|name| one[*name] == series[*name])
        && guests(one) == guests(series)
        && room(one) == room(series)
}

fn guests(stored: &Stored) -> BTreeSet<String> {
    let guests = stored.guests.iter();
    guests.map(|guest| guest.email.to_lowercase()).collect()
}

/// Whether two series repeat in the same way. Google can write the same lines in another order.
pub(super) fn same_lines(a: &[String], b: &[String]) -> bool {
    parts(a) == parts(b)
}

fn parts(lines: &[String]) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for line in lines {
        let line = line.trim().to_uppercase();
        let Some((name, values)) = line.split_once(':') else {
            all.insert(line);
            continue;
        };
        if name == "RRULE" {
            let mut rule: Vec<&str> = values.split(';').collect();
            rule.retain(|part| !part.is_empty() && *part != "INTERVAL=1");
            rule.sort_unstable();
            all.insert(format!("RRULE:{}", rule.join(";")));
        } else {
            all.extend(values.split(',').map(|value| format!("{name}:{value}")));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_rule_in_another_order_is_the_same() {
        let lines = |all: &[&str]| -> Vec<String> { all.iter().map(|l| (*l).to_owned()).collect() };
        let ours = lines(&[
            "RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=4",
            "EXDATE:20270118T090000Z,20270125T090000Z",
        ]);
        let same = lines(&[
            "EXDATE:20270125T090000Z",
            "RRULE:FREQ=WEEKLY;INTERVAL=1;COUNT=4;BYDAY=MO",
            "EXDATE:20270118T090000Z",
        ]);
        assert!(same_lines(&ours, &same));
        for other in [
            &["RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4"][..],
            &["RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=4"],
            &[],
        ] {
            assert!(!same_lines(&ours, &lines(other)), "{other:?}");
        }
    }

    #[test]
    fn a_change_is_known_by_its_own_name() {
        let mut value = json!({"summary": "Plan"});
        assert!(!is_signed(&value, "w1"));
        sign(&mut value, "w1");
        assert!(is_signed(&value, "w1") && !is_signed(&value, "w2"));
    }
}
