//! What someone wrote in a place that they can't open any more. They get it back once, to
//! copy.
//!
//! The words of a channel say enough by themselves. Elsewhere a draft has a name that says
//! where it was, because by then nobody can ask the server for a title any more. The names
//! are in the same stream, so they go with it.
use aulora_storage::Store;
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

fn has_words(text: &str) -> bool {
    !text.trim().is_empty()
}

/// The words of all drafts that have a name.
fn named(store: &Store, stream: &str, places: &Places) -> Vec<Rescued> {
    let words = |(slot, (place, field)): (&String, &(String, Option<String>))| {
        let mut text = store.draft(stream, slot).ok()?.text;
        if let Some(field) = field {
            let whole: serde_json::Value = decode(text.as_bytes())?;
            text = whole[field.as_str()].as_str()?.to_owned();
        }
        let place = place.clone();
        has_words(&text).then_some(Rescued { place, text })
    };
    places.iter().filter_map(words).collect()
}

/// Everything that was written in these streams and not sent: the drafts, and the words of each
/// message that waits or failed, with its ID.
pub(crate) fn unsent(store: &Store, streams: &[&str]) -> (Vec<Rescued>, Vec<(String, Rescued)>) {
    let unnamed = |text: String| Rescued {
        place: String::new(),
        text,
    };
    let mut drafts = vec![];
    for stream in streams {
        if stream.starts_with("chat:") {
            let texts = store.drafts(stream).unwrap_or_default().texts.into_iter();
            drafts.extend(texts.filter(|text| has_words(text)).map(unnamed));
        } else {
            drafts.extend(named(store, stream, &places(store, stream)));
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
    (drafts, messages)
}

/// Takes the drafts with a name whose slots begin with this.
pub(crate) fn take(store: &mut Store, stream: &str, prefix: &str) -> Vec<Rescued> {
    let (own, others): (Places, Places) = places(store, stream)
        .into_iter()
        .partition(|(slot, _)| slot.starts_with(prefix));
    let words = named(store, stream, &own);
    if !own.is_empty() {
        for slot in own.keys() {
            clear_draft(store, stream, slot);
        }
        keep(store, stream, &others);
    }
    words
}
