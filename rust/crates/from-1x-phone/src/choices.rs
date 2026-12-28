//! What somebody chose for calls and sounds on this phone: `choices.json`, by the rules of
//! `packages/core/src/choices-handoff.ts`. Only what is named here ever gets into it.
use serde_json::{Map, Value, json};

use crate::{Entries, SOUNDS, VOICE, value};

const OF_CALLS: [&str; 18] = [
    "echoCancellation",
    "noiseSuppression",
    "enhancedNoiseSuppression",
    "voiceIsolation",
    "autoGainControl",
    "inputVolume",
    "outputVolume",
    "pushToTalk",
    "noiseGateThreshold",
    "mirrorCamera",
    "videoResolution",
    "backgroundBlur",
    "screenCodec",
    "streamResolution",
    "streamFrameRate",
    "streamAudio",
    "joinMuted",
    "joinWithCamera",
];
const OF_SOUNDS: [&str; 2] = ["enabled", "volume"];
const EVENTS: [&str; 6] = [
    "message",
    "mention",
    "call-ring",
    "call-connect",
    "call-join",
    "call-leave",
];
/// The person's own picture, which stays in 1.x.
const OWN_PICTURE: &str = "custom";

fn named(from: &Value, names: &[&str]) -> Map<String, Value> {
    let known = names
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), from.get(*name)?.clone())));
    known.collect()
}

/// The file for a store that could be read. Whatever nobody has changed isn't in it. Nothing if
/// what is there about calls makes no sense: then nobody knows whether someone hid their room.
pub fn file(entries: &Entries) -> Option<String> {
    let calls = match value(entries, VOICE) {
        Some(text) => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object)?,
        None => json!({}),
    };
    let mut voice = named(&calls, &OF_CALLS);
    let picture = &calls["backgroundImage"];
    let effect = match &calls["backgroundEffect"] {
        // Nobody chose one.
        Value::Null => json!("none"),
        // Without the picture, the room would show. A blur keeps it hidden.
        effect if *effect == "image" && *picture == OWN_PICTURE => json!("blur"),
        effect => effect.clone(),
    };
    voice.insert("backgroundEffect".into(), effect);
    if !picture.is_null() && *picture != OWN_PICTURE {
        voice.insert("backgroundImage".into(), picture.clone());
    }
    let sounds = value(entries, SOUNDS).and_then(|text| serde_json::from_str::<Value>(text).ok());
    let sounds = sounds.filter(Value::is_object).map(|all| {
        let mut sounds = named(&all, &OF_SOUNDS);
        sounds.insert("events".into(), named(&all["events"], &EVENTS).into());
        sounds
    });
    let file = json!({"format": "aulora-choices-handoff", "version": 1, "theme": null,
        "messageAlignment": null, "voice": voice, "sounds": sounds});
    Some(file.to_string())
}
