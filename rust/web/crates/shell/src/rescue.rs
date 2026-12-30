//! What someone wrote in a place that they can't open any more. They get it back once, to
//! copy.
//!
//! The words of a channel say enough by themselves. Elsewhere a draft has a name that says
//! where it was, because by then nobody can ask the server for a title any more. The names
//! are in the same stream, so they go with it.
use aulora_storage::{Error, Result, Store};
use aulora_web_client::decode;
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rescued {
    /// Such as "Comment on …". Empty for the words of a channel.
    pub place: String,
    pub text: String,
}

/// The name of a draft. They are in a list, because a map of them would bring one more copy of the
/// code for maps into the first screen.
struct Named {
    slot: String,
    place: String,
    /// The one with the words, if the draft is JSON.
    field: Option<String>,
}

/// The slot of the names. No other one begins with a colon.
const PLACES: &str = ":places";

/// In the order of their slots. Each is stored as `"slot": ["place", "field"]`.
fn places(store: &Store, stream: &str) -> Vec<Named> {
    let kept = store.draft(stream, PLACES).unwrap_or_default();
    let Some(Value::Object(all)) = decode(kept.text.as_bytes()) else {
        return vec![];
    };
    let named = |(slot, own): (&String, &Value)| {
        Some(Named {
            slot: slot.clone(),
            place: own.get(0)?.as_str()?.to_owned(),
            field: own.get(1)?.as_str().map(str::to_owned),
        })
    };
    all.iter().filter_map(named).collect()
}

fn write(store: &mut Store, stream: &str, slot: &str, text: &str) {
    if let Ok(before) = store.draft(stream, slot)
        && before.text != text
    {
        let _ = store.save_draft(stream, slot, before.revision, text);
    }
}

fn keep(store: &mut Store, stream: &str, places: &[Named]) {
    let text = if places.is_empty() {
        String::new()
    } else {
        let mut all = Map::new();
        for Named { slot, place, field } in places {
            let field = field.as_deref().map_or(Value::Null, Value::from);
            let own = vec![Value::from(place.as_str()), field];
            all.insert(slot.clone(), Value::Array(own));
        }
        serde_json::to_string(&Value::Object(all)).unwrap_or_default()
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
    all.retain(|own| own.slot != slot);
    if let Some((place, field)) = place {
        let slot = slot.to_owned();
        all.push(Named { slot, place, field });
    }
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
fn named(store: &Store, stream: &str, places: &[Named]) -> (Vec<Rescued>, bool) {
    let mut is_damaged = false;
    let words = |Named { slot, place, field }: &Named| {
        let mut text = store.draft(stream, slot).ok()?.text;
        if let Some(field) = field.as_ref().filter(|_| has_words(&text)) {
            let whole: Option<Value> = decode(text.as_bytes());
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
        let saved: Option<Value> = decode(&one.payload);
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
    let (own, others): (Vec<Named>, Vec<Named>) = places(store, stream)
        .into_iter()
        .partition(|own| own.slot.starts_with(prefix));
    let mut slots = own.iter().map(|own| own.slot.as_str()).chain([PLACES]);
    let is_damaged = slots.any(|slot| is_unread(&store.draft(stream, slot)));
    let (words, is_wordless) = named(store, stream, &own);
    if !own.is_empty() {
        for Named { slot, .. } in &own {
            clear_draft(store, stream, slot);
        }
        keep(store, stream, &others);
    }
    (words, is_damaged || is_wordless)
}
