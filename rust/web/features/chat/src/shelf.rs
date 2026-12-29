//! What this browser keeps of a channel: messages for the next start, and the
//! index of the search. The store encrypts all of it.
//!
//! The stored messages between the *floor* and the end have no gaps, so they
//! can be shown as they are. Older ones get here through an event about them,
//! or after a jump into the past, and only the search uses those.
use aulora_api::{
    Id,
    chat::{ChannelSnapshot, Message, Quote, Window},
};
use aulora_client_chat::{
    Floor,
    track::{quote_of, searchable},
};
use aulora_storage::{Change, Collection, Document, Edge, Event, Record, SearchText, Store};
use aulora_web_client::decode;
use aulora_web_shell::clear_draft;
use aulora_web_storage::Local;

/// Its records' positions are the places where complete history begins.
const FLOOR: Collection = match Collection::custom(16) {
    Some(collection) => collection,
    None => panic!("a custom number"),
};
/// The first messages on screen after a start.
const FIRST: usize = 100;

/// Where another text for a message is among the drafts of its channel.
pub fn edit_slot(message: &Id) -> String {
    format!("edit:{message}")
}

fn text(message: &Message) -> Option<SearchText> {
    Some(SearchText {
        text: searchable(message)?.to_owned(),
        order: message.at,
        thread: message.thread.as_ref().map(ToString::to_string),
    })
}

fn change(message: &Message, revision: i64) -> Change {
    let collection = Collection::MESSAGES;
    if message.deleted_at.is_some() && message.replies.is_none() {
        return Change::Delete {
            collection,
            key: message.id.to_string(),
            revision,
        };
    }
    let mut kept = message.clone();
    if let Some(quote) = &mut kept.reply_to {
        // The quoted message can be deleted without an event about this one,
        // so its words must not stay in here.
        quote.excerpt = None;
    }
    Change::Put {
        collection,
        record: Record {
            key: message.id.to_string(),
            revision,
            position: message.seq,
            body: serde_json::to_vec(&kept).unwrap_or_default(),
        },
        search: text(message),
    }
}

/// Each floor has a key of its own. The lowest one counts.
fn put_floor(floor: Floor, revision: i64) -> Change {
    Change::Put {
        collection: FLOOR,
        record: Record {
            key: floor.at.to_string(),
            revision,
            position: floor.at,
            body: vec![u8::from(floor.whole)],
        },
        search: None,
    }
}

fn floor(store: &Store, stream: &str) -> Option<Floor> {
    let lowest = store.records(stream, FLOOR, Edge::Oldest, 1).ok()?;
    let lowest = lowest.first()?;
    Some(Floor {
        at: lowest.position,
        whole: lowest.body.first() == Some(&1),
    })
}

/// The messages of a window, and where complete history begins with them, if that changes.
fn changes(window: &Window, floor: Option<Floor>, revision: i64) -> Vec<Change> {
    let messages = window.messages.iter().map(|m| change(m, revision));
    let floor = floor.map(|floor| put_floor(floor, revision));
    messages.chain(floor).collect()
}

/// Replaces what was kept of the channel.
pub fn snapshot(local: &Local, stream: &str, head: i64, found: &ChannelSnapshot) {
    let changes = changes(&found.window, Floor::of(&found.window), head);
    // Without it, the next start asks for everything again.
    let _ = local.with(|store| store.snapshot(stream, head, &changes));
}

pub fn event(local: &Local, stream: &str, seq: i64, message: Option<&Message>) {
    let changes = message.map(|m| change(m, seq)).into_iter().collect();
    let _ = local.with(|store| store.apply(stream, &[Event { seq, changes }]));
    if let Some(gone) = message.filter(|message| message.deleted_at.is_some()) {
        local.with(|store| clear_draft(store, stream, &edit_slot(&gone.id)));
    }
}

/// Keeps the page before the message with the seq `before`. The server read it
/// when the stream was at `as_of` or later. It joins what is kept only if it
/// touches that.
pub fn page(local: &Local, stream: &str, as_of: i64, before: i64, window: &Window) {
    let _ = local.with(|store| {
        let floor = floor(store, stream).and_then(|old| old.lowered(before, window));
        store.history(stream, as_of, &changes(window, floor, as_of))
    });
}

pub fn cursor(local: &Local, stream: &str) -> Option<i64> {
    local.with(|store| store.cursor(stream)).ok().flatten()
}

/// Up to `limit` messages outside of threads, before `end` or up to the newest.
/// `None` if there are none.
fn read(local: &Local, stream: &str, end: Option<&Record>, limit: usize) -> Option<Window> {
    local.with(|store| {
        let floor = floor(store, stream)?;
        let mut found: Vec<Message> = vec![];
        let mut end = end.cloned();
        let mut start = false;
        while found.len() < limit && !start {
            let edge = end.as_ref().map_or(Edge::Newest, Edge::Before);
            let page = store
                .records(stream, Collection::MESSAGES, edge, FIRST)
                .ok()?;
            start = page.len() < FIRST || page[0].position <= floor.at;
            end = page.first().cloned().or(end);
            for record in page.iter().rev().filter(|r| r.position >= floor.at) {
                let message: Option<Message> = decode(&record.body);
                found.extend(message.filter(|m| m.thread.is_none()));
            }
        }
        found.truncate(limit);
        found.reverse();
        for message in &mut found {
            if let Some(quote) = &message.reply_to {
                let quoted = store
                    .record(stream, Collection::MESSAGES, quote.id.as_str())
                    .ok()
                    .flatten()
                    .and_then(|r| decode::<Message>(&r.body));
                let quote = quoted.map_or_else(|| unknown(quote), |m| quote_of(&m));
                message.reply_to = Some(quote);
            }
        }
        let first = found.first()?.seq;
        let whole = floor.whole && first <= floor.at;
        Some(Window {
            messages: found,
            older: !whole,
            newer: false,
        })
    })
}

/// A quote whose message isn't here. An empty excerpt means "ask for it".
fn unknown(quote: &Quote) -> Quote {
    Quote {
        excerpt: Some(String::new()),
        ..quote.clone()
    }
}

/// What to show before the server answers.
pub fn newest(local: &Local, stream: &str) -> Option<Window> {
    read(local, stream, None, FIRST)
}

/// The kept page before a message.
pub fn older(local: &Local, stream: &str, first: &Message) -> Option<Window> {
    let edge = Record {
        key: first.id.to_string(),
        revision: 0,
        position: first.seq,
        body: vec![],
    };
    read(local, stream, Some(&edge), FIRST)
}

/// For the index only.
pub fn document(message: &Message, revision: i64) -> Document {
    Document {
        id: message.id.to_string(),
        revision,
        text: text(message),
    }
}

/// The quotes that [`newest`] or [`older`] couldn't fill in.
pub fn missing_quotes<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<Id> {
    let mut missing: Vec<Id> = messages
        .into_iter()
        .filter_map(|m| m.reply_to.as_ref())
        .filter(|q| q.excerpt.as_deref() == Some(""))
        .map(|q| q.id.clone())
        .collect();
    missing.sort();
    missing.dedup();
    missing
}
