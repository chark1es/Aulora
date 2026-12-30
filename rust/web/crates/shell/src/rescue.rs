//! What someone wrote in a place that they can't open any more. They get it back once, to
//! copy.
//!
//! The words of a channel say enough by themselves. Elsewhere a draft has a name that says
//! where it was, because by then nobody can ask the server for a title any more. The names
//! are in the same stream, so they go with it.
use aulora_storage::{Error, Result, Store};
use aulora_web_client::decode;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rescued {
    /// Such as "Comment on …". Empty for the words of a channel.
    pub place: String,
    pub text: String,
}

/// The names by slot. Second is the field with the words, if the draft is JSON.
type Places = BTreeMap<String, (String, Option<String>)>;

/// The slot of the names. No other one begins with a colon.
const PLACES: &str = ":places";

fn places(store: &Store, stream: &str) -> Places {
    let kept = store.draft(stream, PLACES).unwrap_or_default();
    decode(kept.text.as_bytes()).unwrap_or_default()
}

fn write(store: &mut Store, stream: &str, slot: &str, text: &str) {
    if let Ok(before) = store.draft(stream, slot)
        && before.text != text
    {
        let _ = store.save_draft(stream, slot, before.revision, text);
    }
}

fn keep(store: &mut Store, stream: &str, places: &Places) {
    let text = if places.is_empty() {
        String::new()
    } else {
        serde_json::to_string(places).unwrap_or_default()
    };
    write(store, stream, PLACES, &text);
}

/// Names a draft, or forgets its name.
pub(crate) fn name(
    store: &mut Store,
    stream: &str,
    slot: &str,
    place: Option<(String, Option<String>)>,
) {
    let mut all = places(store, stream);
    match place {
        Some(place) => all.insert(slot.to_owned(), place),
        None => all.remove(slot),
    };
    keep(store, stream, &all);
}

/// Deletes a draft that nobody needs any more.
pub fn clear_draft(store: &mut Store, stream: &str, slot: &str) {
    write(store, stream, slot, "");
}

/// Deletes the draft of a text that the server has now, unless it is another one by then.
pub(crate) fn clear_sent(store: &mut Store, stream: &str, slot: &str, sent: &str) {
    if store.draft(stream, slot).is_ok_and(|now| now.text == sent) {
        clear_draft(store, stream, slot);
    }
}

fn has_words(text: &str) -> bool {
    !text.trim().is_empty()
}

/// The words of all drafts that have a name. Second is whether one of them has no field for its
/// words, such as a note that was too long for that.
fn named(store: &Store, stream: &str, places: &Places) -> (Vec<Rescued>, bool) {
    let mut is_damaged = false;
    let words = |(slot, (place, field)): (&String, &(String, Option<String>))| {
        let mut text = store.draft(stream, slot).ok()?.text;
        if let Some(field) = field.as_ref().filter(|_| has_words(&text)) {
            let whole: Option<serde_json::Value> = decode(text.as_bytes());
            let own = whole.and_then(|whole| Some(whole[field.as_str()].as_str()?.to_owned()));
            is_damaged |= own.is_none();
            text = own?;
        }
        let place = place.clone();
        has_words(&text).then_some(Rescued { place, text })
    };
    let found = places.iter().filter_map(words).collect();
    (found, is_damaged)
}

/// Whether there can be words that nobody gets back. A stream that is already being deleted was
/// asked before.
fn is_unread<T>(found: &Result<T>) -> bool {
    matches!(found, Err(error) if *error != Error::Denied)
}

/// Everything that was written somewhere and not sent.
pub(crate) struct Unsent {
    pub drafts: Vec<Rescued>,
    /// The words of each message that waits or failed, with its ID.
    pub messages: Vec<(String, Rescued)>,
    /// Something is there too, and can't be read.
    pub is_damaged: bool,
}

pub(crate) fn unsent(store: &Store, streams: &[&str]) -> Unsent {
    let unnamed = |text: String| Rescued {
        place: String::new(),
        text,
    };
    let (mut drafts, mut is_damaged) = (vec![], false);
    for stream in streams {
        let found = store.drafts(stream);
        is_damaged |= is_unread(&found);
        let found = found.unwrap_or_default();
        is_damaged |= found.damaged;
        if stream.starts_with("chat:") {
            let texts = found.texts.into_iter();
            drafts.extend(texts.filter(|text| has_words(text)).map(unnamed));
        } else {
            let (words, is_wordless) = named(store, stream, &places(store, stream));
            drafts.extend(words);
            is_damaged |= is_wordless;
        }
    }
    let mut messages = vec![];
    for one in store.operations().unwrap_or_default() {
        if !streams.contains(&one.stream.as_str()) {
            continue;
        }
        let saved: Option<serde_json::Value> = decode(&one.payload);
        let body = saved.and_then(|saved| Some(saved["args"]["body"].as_str()?.to_owned()));
        if let Some(body) = body.filter(|body| has_words(body)) {
            messages.push((one.id, unnamed(body)));
        }
    }
    Unsent {
        drafts,
        messages,
        is_damaged,
    }
}

/// Takes the drafts with a name whose slots begin with this. Second is whether one of them, or
/// the names, can't be read.
pub(crate) fn take(store: &mut Store, stream: &str, prefix: &str) -> (Vec<Rescued>, bool) {
    let (own, others): (Places, Places) = places(store, stream)
        .into_iter()
        .partition(|(slot, _)| slot.starts_with(prefix));
    let mut slots = own.keys().map(String::as_str).chain([PLACES]);
    let is_damaged = slots.any(|slot| is_unread(&store.draft(stream, slot)));
    let (words, is_wordless) = named(store, stream, &own);
    if !own.is_empty() {
        for slot in own.keys() {
            clear_draft(store, stream, slot);
        }
        keep(store, stream, &others);
    }
    (words, is_damaged || is_wordless)
}
