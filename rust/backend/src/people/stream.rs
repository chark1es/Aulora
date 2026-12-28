//! `people`, the feed that every member follows.
use super::{PEOPLE, presence, profiles::persons};
use crate::{Error, Event, Result, Stream, View, access};
use aulora_api::people::{PeopleSnapshot, Presence};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) struct People;

/// Whom an event is about.
fn subjects(event: &Event) -> Vec<String> {
    let ids = match event.kind.as_str() {
        "presence" => event.data["ids"].as_array().cloned().unwrap_or_default(),
        _ => vec![event.data["id"].clone()],
    };
    ids.iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

/// For each event the people whom no later event of its kind names. Everything
/// is read from now, so the last one says all that the earlier ones would.
fn latest(events: &[Event]) -> Vec<Vec<String>> {
    let mut named: HashSet<(&str, String)> = HashSet::new();
    let mut latest: Vec<Vec<String>> = events
        .iter()
        .rev()
        .map(|event| {
            let mut ids = subjects(event);
            ids.retain(|id| named.insert((event.kind.as_str(), id.clone())));
            ids
        })
        .collect();
    latest.reverse();
    latest
}

impl Stream for People {
    const PREFIX: &'static str = PEOPLE;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        access::browse(view).await
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let me = presence::own(&state, view.db(), &user, now).await?;
        Ok(serde_json::to_value(PeopleSnapshot { me })?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, now) = (view.state.clone(), view.now);
        let latest = latest(events);
        let wanted = |kind: &str| -> Vec<String> {
            events
                .iter()
                .zip(&latest)
                .filter(|(event, _)| event.kind == kind)
                .flat_map(|(_, ids)| ids.iter().cloned())
                .collect()
        };
        // Read once for the whole batch, not once for each event.
        let mut present: HashMap<String, Presence> = HashMap::new();
        for presence in presence::present(&state, view.db(), &wanted("presence"), now).await? {
            present.insert(presence.user.to_string(), presence);
        }
        let mut people = HashMap::new();
        for person in persons(&state, view.db(), &wanted("profile"), now).await? {
            if person.member.is_some() {
                people.insert(person.user.to_string(), person);
            }
        }
        events
            .iter()
            .zip(&latest)
            .map(|(event, ids)| {
                Ok(match event.kind.as_str() {
                    "presence" => {
                        let list: Vec<_> = ids.iter().filter_map(|id| present.remove(id)).collect();
                        (!list.is_empty())
                            .then(|| serde_json::to_value(list))
                            .transpose()?
                    }
                    "profile" => ids
                        .iter()
                        .find_map(|id| people.remove(id))
                        .map(serde_json::to_value)
                        .transpose()?,
                    _ => None,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_batch_tells_each_change_once_and_last() {
        let event = |kind: &str, data| Event {
            seq: 0,
            kind: kind.into(),
            data,
        };
        let events = [
            event("presence", json!({"ids": ["a", "b"]})),
            event("profile", json!({"id": "a"})),
            event("presence", json!({"ids": ["b", "c"]})),
            event("presence", json!({"ids": ["c"]})),
            event("profile", json!({"id": "a"})),
        ];
        assert_eq!(
            latest(&events),
            [vec!["a"], vec![], vec!["b"], vec!["c"], vec!["a"]]
        );
    }
}
