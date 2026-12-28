//! The newest transcripts, and the lines of one while people speak.
use super::{
    LIBRARY,
    library::{self, PAGE},
    reader, session, settings,
};
use crate::{Error, Event, Result, Stream, View, stored_id};
use aulora_api::{
    Id,
    transcripts::{Library, Line, LiveTranscript, Transcript, TranscriptChange},
};
use serde_json::Value;
use std::collections::HashMap;

/// Lines that a call shows at once.
const LIVE: i64 = 80;

fn ids(events: &[Event], kind: &str) -> Result<Vec<Id>> {
    let ids = events.iter().filter(|event| event.kind == kind);
    ids.filter_map(|event| event.data["id"].as_str())
        .map(|id| stored_id(id.to_owned()))
        .collect()
}

pub(super) struct Newest;
impl Stream for Newest {
    const PREFIX: &'static str = LIBRARY;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        let (user, now) = (view.caller.user.clone(), view.now);
        reader(view.db(), &user, now).await.map(drop)
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let rows = library::newest(db, None, PAGE).await?;
        let library = Library {
            transcripts: rows
                .iter()
                .map(|row| library::show(&state, reader, &user, row))
                .collect(),
            service: settings::load(db).await?.service(&state, now),
        };
        Ok(serde_json::to_value(library)?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let rows = library::named(db, &ids(events, "transcript")?).await?;
        let seen: HashMap<Id, Transcript> = rows
            .iter()
            .map(|row| (row.id.clone(), library::show(&state, reader, &user, row)))
            .collect();
        let service = settings::load(db).await?.service(&state, now);
        let mut data = Vec::with_capacity(events.len());
        for event in events {
            data.push(match event.kind.as_str() {
                "transcript" => {
                    let id = event.data["id"].as_str().unwrap_or_default();
                    let id = stored_id(id.to_owned())?;
                    let transcript = seen.get(&id).cloned();
                    Some(serde_json::to_value(TranscriptChange { id, transcript })?)
                }
                "service" => Some(serde_json::to_value(&service)?),
                _ => None,
            });
        }
        Ok(data)
    }
}

pub(super) struct Live;
impl Stream for Live {
    const PREFIX: &'static str = "transcript";

    /// A deleted one doesn't exist, and so its readers stop.
    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        reader(view.db(), &user, now).await?;
        let id = Id::new(key).ok_or_else(Error::not_found)?;
        match session::find(view.db(), &id).await? {
            Some(_) => Ok(()),
            None => Err(Error::not_found()),
        }
    }

    async fn snapshot(view: &mut View, key: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let id = Id::new(key).ok_or_else(Error::not_found)?;
        let found = session::find(db, &id).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let live = LiveTranscript {
            transcript: library::show(&state, reader, &user, &found),
            lines: library::last_lines(&state, db, &id, LIVE).await?,
        };
        Ok(serde_json::to_value(live)?)
    }

    async fn hydrate(view: &mut View, key: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let id = Id::new(key).ok_or_else(Error::not_found)?;
        let found = session::find(db, &id).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let transcript = library::show(&state, reader, &user, &found);
        let lines = library::named_lines(&state, db, &ids(events, "line")?).await?;
        let lines: HashMap<&str, &Line> =
            lines.iter().map(|line| (line.id.as_str(), line)).collect();
        let mut data = Vec::with_capacity(events.len());
        for event in events {
            let line = event.data["id"].as_str().and_then(|id| lines.get(id));
            data.push(match (event.kind.as_str(), line) {
                ("transcript", _) => Some(serde_json::to_value(&transcript)?),
                ("line", Some(line)) => Some(serde_json::to_value(line)?),
                _ => None,
            });
        }
        Ok(data)
    }
}
