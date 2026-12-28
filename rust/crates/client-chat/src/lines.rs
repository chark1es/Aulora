//! The words for lines that the server writes about something that happened.
use aulora_api::chat::System;

/// What the author of the line did, after their name and without a full stop. Nothing for a
/// line that this version doesn't know.
pub fn happened(system: &System) -> Option<&'static str> {
    Some(match system.kind.as_str() {
        "pin" => "pinned a message",
        // The bot has left, so that nobody who comes later reads what was written to it.
        "bot.token" => {
            "gave this bot a new key, so it can’t read this conversation any more. Write to it \
             again to begin a new one"
        }
        "bot.code" => {
            "gave this bot a new program, so it can’t read this conversation any more. Write to \
             it again to begin a new one"
        }
        "bot.rights" => {
            "let this bot read more, but nothing that was written here before. Write to it again \
             to begin a new conversation"
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_has_words_or_nothing() {
        let line = |kind: &str| System {
            kind: kind.into(),
            target: None,
        };
        assert_eq!(happened(&line("pin")), Some("pinned a message"));
        for kind in ["bot.token", "bot.code", "bot.rights"] {
            let words = happened(&line(kind)).unwrap();
            assert!(
                words.contains("this bot") && !words.ends_with('.'),
                "{words}"
            );
        }
        assert_eq!(happened(&line("from.later")), None);
    }
}
