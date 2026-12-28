//! What somebody chose for this device in 1.x. Each part goes to the part of 2.0 that has it.
use std::{collections::BTreeMap, path::Path};

use serde_json::{Value, json};

use crate::read::{Found, file, is};

/// Longer than any choices.
const MOST: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    System,
    Dark,
    Light,
}

/// The sounds of notices and calls.
#[derive(Clone, Debug, PartialEq)]
pub struct Sounds {
    pub enabled: bool,
    /// From 0 to 2, where 1 leaves a sound as it is.
    pub volume: f32,
    /// A switch for each that 1.x named: `message`, `mention`, `call-ring`, `call-connect`,
    /// `call-join` and `call-leave`. One can be missing.
    pub events: BTreeMap<String, bool>,
}

/// A part of the choices. See [`Past::chosen`](crate::Past::chosen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Theme,
    Voice,
    Sounds,
}

impl Part {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Voice => "voice",
            Self::Sounds => "sounds",
        }
    }
}

/// Nothing for a part that nobody changed. The default of 2.0 counts then.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Choices {
    pub theme: Option<Theme>,
    pub voice: Option<String>,
    pub sounds: Option<Sounds>,
}

fn sounds(value: &Value) -> Option<Sounds> {
    let volume = value["volume"].as_f64().filter(|it| it.is_finite());
    let events = value["events"].as_object().into_iter().flatten();
    let events = events.filter_map(|(name, on)| Some((name.clone(), on.as_bool()?)));
    Some(Sounds {
        enabled: value["enabled"].as_bool()?,
        volume: volume.unwrap_or(1.).clamp(0., 2.) as f32,
        events: events.collect(),
    })
}

/// A file like that of 1.x with nothing else in it, because that is what reads it. Empty if it
/// isn't what 1.x writes.
fn voice(value: &Value) -> Option<String> {
    let voice = match &value["voice"] {
        Value::Null => return None,
        Value::Object(voice) => voice,
        _ => return Some(String::new()),
    };
    let file = json!({"format": value["format"], "version": value["version"], "voice": voice});
    Some(file.to_string())
}

/// Without the file nobody chose anything. One that can't be read says at least that somebody
/// can have hidden their room in calls.
pub(crate) fn choices(folder: &Path) -> Choices {
    let found = file(folder, "choices.json", MOST, |value| {
        is(value, "aulora-choices-handoff").then(|| Choices {
            theme: match value["theme"].as_str() {
                Some("system") => Some(Theme::System),
                Some("dark") => Some(Theme::Dark),
                Some("light") => Some(Theme::Light),
                _ => None,
            },
            voice: voice(value),
            sounds: sounds(&value["sounds"]),
        })
    });
    match found {
        Found::Here(choices) => choices,
        Found::Nothing => Choices::default(),
        Found::Unreadable => Choices {
            voice: Some(String::new()),
            ..Choices::default()
        },
    }
}
