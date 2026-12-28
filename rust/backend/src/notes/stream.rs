//! The live library.
use super::{NOTES, folders, pages, read, tags};
use crate::{Error, Event, Result, Stream, View, access::superseded};
use aulora_api::{
    Id,
    notes::{FolderChange, Library, NoteChange, TagChange},
};
use serde_json::Value;
use std::collections::HashMap;

fn subject(event: &Event) -> Option<Id> {
    Id::new(event.data["id"].as_str()?)
}

pub(super) struct Notes;
impl Stream for Notes {
    const PREFIX: &'static str = NOTES;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        read(view).await
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let state = view.state.clone();
        let db = view.db();
        let page = pages::page(&state, db, None).await?;
        Ok(serde_json::to_value(Library {
            folders: folders::load(&state, db, None).await?,
            tags: tags::load(&state, db, None).await?,
            notes: page.notes,
            next: page.next,
        })?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let state = view.state.clone();
        let db = view.db();
        let wanted = |kind: &str| -> Vec<Id> {
            (0..events.len())
                .filter(|at| events[*at].kind == kind && !superseded(events, *at))
                .filter_map(|at| subject(&events[at]))
                .collect()
        };
        let texts = |ids: Vec<Id>| -> Vec<String> { ids.into_iter().map(String::from).collect() };
        // Read once for the whole batch, not once for each event.
        let mut found_folders = HashMap::new();
        for folder in folders::load(&state, db, Some(texts(wanted("folder")))).await? {
            found_folders.insert(folder.id.clone(), folder);
        }
        let mut found_tags = HashMap::new();
        for tag in tags::load(&state, db, Some(texts(wanted("tag")))).await? {
            found_tags.insert(tag.id.clone(), tag);
        }
        let mut found_notes = HashMap::new();
        for note in pages::load(&state, db, &wanted("note")).await? {
            found_notes.insert(note.id.clone(), note);
        }
        let mut data = Vec::with_capacity(events.len());
        for (at, event) in events.iter().enumerate() {
            let id = subject(event).filter(|_| !superseded(events, at));
            data.push(match (event.kind.as_str(), id) {
                ("folder", Some(id)) => {
                    let folder = found_folders.remove(&id);
                    Some(serde_json::to_value(FolderChange { id, folder })?)
                }
                ("tag", Some(id)) => {
                    let tag = found_tags.remove(&id);
                    Some(serde_json::to_value(TagChange { id, tag })?)
                }
                ("note", Some(id)) => {
                    let note = found_notes.remove(&id);
                    Some(serde_json::to_value(NoteChange { id, note })?)
                }
                _ => None,
            });
        }
        Ok(data)
    }
}
