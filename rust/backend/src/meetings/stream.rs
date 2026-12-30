//! What each account sees of meetings, and of who waits at their doors.
use super::{
    STREAM, door, guests,
    store::{self, Viewer},
};
use crate::{Answer, Error, Event, Result, State, Stream, View, access, stored_id};
use aulora_api::{
    Code, Id,
    access::Addon,
    guests::LobbyChange,
    meetings::{
        GetMeeting, ListMeetings, Meeting, MeetingChange, Meetings, Waiting, WaitingChange,
        WaitingState,
    },
};
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};

const WINDOW_MS: i64 = 90 * 24 * 60 * 60 * 1000;
const MAX_LIST: i64 = 100;
/// Rows that one answer looks at. Most of them are visible to most people.
const BATCH: i64 = 200;

/// Splits the people at the door into the viewer's own and those that they answer.
fn door_for(
    viewer: &Viewer,
    hosted: impl Fn(&Id) -> bool,
    there: Vec<Waiting>,
) -> (Vec<Waiting>, Vec<Waiting>) {
    let (own, others): (Vec<_>, Vec<_>) = there
        .into_iter()
        .partition(|waiting| waiting.user == viewer.user);
    let answers =
        |waiting: &Waiting| waiting.state == WaitingState::Waiting && hosted(&waiting.meeting);
    (own, others.into_iter().filter(answers).collect())
}

async fn all(view: &mut View) -> Result<Meetings> {
    let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
    let db = view.db();
    let viewer = store::viewer(db, &user, now).await?;
    let settings = access::settings(db).await?;
    let rows = match settings.addons.contains(&Addon::ScheduledCalls) {
        true => store::live(db).await?,
        false => Vec::new(),
    };
    let ids: Vec<Id> = rows.iter().map(|row| row.id.clone()).collect();
    let meetings = store::show(&state, db, &viewer, rows, now).await?;
    let there = door::at_the_door(db, &ids.iter().collect::<Vec<_>>(), now).await?;
    let hosted = |id: &Id| {
        let mut own = meetings.iter().filter(|meeting| meeting.hosts);
        own.any(|meeting| meeting.id == *id)
    };
    let (own, waiting) = door_for(&viewer, hosted, there);
    Ok(Meetings {
        meetings,
        own,
        waiting,
    })
}

fn text<'a>(event: &'a Event, field: &str) -> Option<&'a str> {
    event.data[field].as_str()
}

pub(super) struct Feed;
impl Stream for Feed {
    const PREFIX: &'static str = STREAM;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        access::browse(view).await?;
        let addons = access::settings(view.db()).await?.addons;
        if addons.contains(&Addon::ScheduledCalls) || addons.contains(&Addon::GuestCalls) {
            return Ok(());
        }
        Err(Error::new(
            Code::Denied,
            "Meetings are turned off for the workspace.",
        ))
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        Ok(serde_json::to_value(all(view).await?)?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let is_own = |event: &Event| text(event, "user").is_none_or(|id| id == user.as_str());
        let everything = events
            .iter()
            .rposition(|event| event.kind == "meetings" && is_own(event));
        // Each is read from now, so only the last one about the same thing counts.
        let mut last: HashMap<(&str, &str), usize> = HashMap::new();
        for (at, event) in events.iter().enumerate() {
            let about = match event.kind.as_str() {
                "meeting" => text(event, "id"),
                "waiting" => text(event, "meeting"),
                "lobby" if is_own(event) => text(event, "call"),
                _ => None,
            };
            // Lobbies aren't in what replaces everything.
            let counts = event.kind == "lobby" || everything.is_none_or(|before| at > before);
            if let Some(about) = about
                && counts
            {
                last.insert((event.kind.as_str(), about), at);
            }
        }
        let viewer = store::viewer(view.db(), &user, now).await?;
        let ids = last
            .keys()
            .filter(|(kind, _)| *kind != "lobby")
            .map(|(_, id)| stored_id((*id).to_owned()))
            .collect::<Result<Vec<_>>>()?;
        let rows = store::named(view.db(), &ids).await?;
        let seen: HashMap<Id, Meeting> = store::show(&state, view.db(), &viewer, rows, now)
            .await?
            .into_iter()
            .map(|meeting| (meeting.id.clone(), meeting))
            .collect();
        let mut data = Vec::with_capacity(events.len());
        for at in 0..events.len() {
            if everything == Some(at) {
                data.push(Some(serde_json::to_value(all(view).await?)?));
                continue;
            }
            let current = last.iter().find(|(_, place)| **place == at);
            let Some(((kind, about), _)) = current else {
                data.push(None);
                continue;
            };
            let id = stored_id((*about).to_owned())?;
            data.push(match *kind {
                "meeting" => {
                    let meeting = seen.get(&id).cloned();
                    Some(serde_json::to_value(MeetingChange { id, meeting })?)
                }
                "waiting" => {
                    let there = door::at_the_door(view.db(), &[&id], now).await?;
                    let hosts = seen.get(&id).is_some_and(|meeting| meeting.hosts);
                    let (mut own, waiting) = door_for(&viewer, |_| hosts, there);
                    let change = WaitingChange {
                        meeting: id,
                        own: own.pop(),
                        waiting,
                    };
                    Some(serde_json::to_value(change)?)
                }
                // Also if it isn't theirs, because it may have been until now. An ID says nothing
                // about the call, and `calls` does the same.
                _ => {
                    let lobby = guests::lobby(&state, view.db(), &user, &id, now).await?;
                    Some(serde_json::to_value(LobbyChange { call: id, lobby })?)
                }
            });
        }
        Ok(data)
    }
}

impl Answer for ListMeetings {
    async fn run(self, view: &mut View) -> Result<Vec<Meeting>> {
        access::browse(view).await?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_addon(db, Addon::ScheduledCalls).await?;
        let viewer = store::viewer(db, &user, now).await?;
        let from = self.from.unwrap_or(now - WINDOW_MS);
        let until = self.until.unwrap_or(now + WINDOW_MS);
        let limit = self.limit.unwrap_or(50).clamp(1, MAX_LIST) as usize;
        let mut found = Vec::new();
        let mut before = self.after.map(|id| (until, id));
        // In 1.x, meetings that one couldn't see used up the places of others.
        while found.len() < limit {
            let after = before.as_ref().map(|(at, id)| (*at, id.as_str()));
            let rows = store::between(db, from, until, after, BATCH).await?;
            let full = rows.len() as i64 == BATCH;
            before = rows.last().map(|row| (row.starts_at, row.id.clone()));
            found.extend(store::show(&state, db, &viewer, rows, now).await?);
            if !full {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }
}

/// Those of these meetings that this person may see now.
pub(crate) async fn seen(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    meetings: &[Id],
    now: i64,
) -> Result<HashSet<Id>> {
    access::require_addon(db, Addon::ScheduledCalls).await?;
    let viewer = store::viewer(db, user, now).await?;
    let rows = store::named(db, meetings).await?;
    let shown = store::show(state, db, &viewer, rows, now).await?;
    Ok(shown.into_iter().map(|meeting| meeting.id).collect())
}

impl Answer for GetMeeting {
    async fn run(self, view: &mut View) -> Result<Meeting> {
        access::browse(view).await?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_addon(db, Addon::ScheduledCalls).await?;
        let viewer = store::viewer(db, &user, now).await?;
        let meeting = store::find(db, &self.meeting).await?;
        let meeting = meeting.ok_or_else(Error::not_found)?;
        store::sees(&state, db, &viewer, &meeting, now).await
    }
}
