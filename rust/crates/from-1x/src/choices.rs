//! What somebody chose for this device in 1.x. Each part goes to the part of 2.0 that has it.
use std::path::Path;

use serde_json::Value;

use crate::read::{Found, file, is};

/// Longer than any choices.
const MOST: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    System,
    Dark,
    Light,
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
    pub sounds: Option<Value>,
}

/// 1.x writes null if nobody changed anything about calls. Everything else that isn't an object
/// is not what 1.x writes, also if there is nothing at all, and then this is empty.
fn voice(value: &Value) -> Option<String> {
    match value.get("voice") {
        Some(Value::Null) => None,
        Some(voice @ Value::Object(_)) => Some(voice.to_string()),
        _ => Some(String::new()),
    }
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
            sounds: Some(value["sounds"].clone()).filter(Value::is_object),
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
