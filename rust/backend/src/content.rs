//! Text that people write in cards and notes: its limits, its encryption and
//! how a search compares it.
use crate::{Error, Result, State};
use aulora_api::{Id, access::Cursor};
use aulora_crypto::Context;
use serde::{Serialize, de::DeserializeOwned};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// A longer text, kept exactly as it was written. It may be empty.
pub(crate) fn limit(value: &str, what: &str, max: usize) -> Result<()> {
    // Bytes first: most texts are far below the limit.
    if value.len() > max && value.chars().count() > max {
        return Err(Error::invalid(format!(
            "{what} can have at most {max} characters."
        )));
    }
    Ok(())
}

pub(crate) fn color(value: &str) -> Result<String> {
    let digits = value.strip_prefix('#').unwrap_or_default();
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err(Error::invalid("A color looks like #1a2b3c."))
    }
}

/// Refuses to delete something that isn't any more as the person saw it when they were asked.
/// Without a revision, an older client asks. Hold the lock or the row until it is deleted.
pub(crate) fn as_seen(seen: Option<i64>, now: i64) -> Result<()> {
    if seen.is_none_or(|seen| seen == now) {
        return Ok(());
    }
    Err(unseen())
}

/// Somebody has been asked whether to delete something, and has not seen all that is in it now.
pub(crate) fn unseen() -> Error {
    Error::conflict(
        "Someone else has changed this meanwhile. Look at it again before you delete it.",
    )
}

/// Seals a text for the record that it belongs to, as 1.x did.
pub(crate) fn seal(state: &State, scope: &'static str, record: &Id, text: &str) -> Result<String> {
    let context = Context::new(scope).record(record.as_str());
    let sealed = state.keys().seal_string(&context, text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// `None` if it can't be opened. One damaged text, or one under a lost key,
/// must not keep people from everything around it.
pub(crate) fn open(
    state: &State,
    scope: &'static str,
    record: &Id,
    sealed: &str,
) -> Option<String> {
    let context = Context::new(scope).record(record.as_str());
    match state.keys().open_string(&context, sealed) {
        Ok(text) => Some(text),
        Err(e) => {
            eprintln!("a stored {scope} can't be opened: {e}");
            None
        }
    }
}

pub(crate) fn seal_json<T: Serialize>(
    state: &State,
    scope: &'static str,
    record: &Id,
    value: &T,
) -> Result<String> {
    seal(state, scope, record, &serde_json::to_string(value)?)
}

pub(crate) fn open_json<T: DeserializeOwned>(
    state: &State,
    scope: &'static str,
    record: &Id,
    sealed: &str,
) -> Option<T> {
    let text = open(state, scope, record, sealed)?;
    let value = serde_json::from_str(&text).ok();
    if value.is_none() {
        // Serde's message could quote the content.
        eprintln!("a stored {scope} has an unknown form");
    }
    value
}

/// Someone wants to change what can't be read now. If the key comes back, the
/// old content must still be there.
pub(crate) fn unreadable() -> Error {
    Error::conflict("This can't be opened, so it can't be changed. Ask whoever runs the server.")
}

/// The form in which two texts are compared: without differences in case, width
/// or the way an accent was typed.
pub(crate) fn fold(text: &str) -> String {
    text.nfkc().collect::<String>().to_lowercase()
}

/// The words of a text as they are written, with where each one starts.
pub(crate) fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let inside = |c: char| c.is_alphanumeric() || c == '_' || is_combining_mark(c);
    text.split(move |c: char| !inside(c))
        .filter(|word| !word.is_empty())
        .map(move |word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
}

/// A cursor as two values for a row comparison.
pub(crate) fn position(cursor: Option<Cursor>) -> (Option<i64>, Option<String>) {
    cursor.map(|c| (c.at, c.id)).unzip()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_where_they_start_in_any_script() {
        let text = "Über_uns: 2 cafe\u{301}s, 東京!";
        let found: Vec<_> = words(text).collect();
        assert_eq!(
            found.iter().map(|(_, word)| *word).collect::<Vec<_>>(),
            ["Über_uns", "2", "cafe\u{301}s", "東京"]
        );
        for (at, word) in found {
            assert!(text[at..].starts_with(word));
        }
        assert_eq!(fold("CAFE\u{301} ＡＢ"), "café ab");
    }

    #[test]
    fn limits_count_characters_and_colors_have_six_digits() {
        assert!(limit("ééé", "It", 3).is_ok());
        assert!(limit("éééé", "It", 3).is_err());
        assert_eq!(color("#A0b1C2").unwrap(), "#a0b1c2");
        for bad in ["", "a0b1c2", "#a0b1c", "#a0b1c2d", "#a0b1cg", "red", "#ééé"] {
            assert!(color(bad).is_err(), "{bad}");
        }
    }
}
