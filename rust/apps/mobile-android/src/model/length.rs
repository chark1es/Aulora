//! How long a message may be. Nothing that someone typed or pasted is cut off without a
//! word: it stays, the screen says what is wrong with it, and it can't be sent.

/// The server refuses longer messages (`MAX_BODY` in `aulora-api`). It counts UTF-16
/// units, as Android does. This covers what someone types, not the short quote that a
/// reply adds.
const MAX_BODY: usize = 4000;

/// What a field takes at all. More would be too much for the file with the drafts, and
/// for what Android keeps of an app.
pub const FIELD: i32 = 20_000;

/// What is wrong with the length of `text`, if anything. `original` is the message that
/// it changes. That can be longer already, because of its quote, and may stay so.
pub fn problem(text: &str, original: Option<&str>) -> Option<String> {
    let units = |text: &str| text.encode_utf16().count();
    let most = original.map_or(0, units).max(MAX_BODY);
    let length = units(text);
    if length >= FIELD as usize {
        return Some(format!(
            "Only the first {FIELD} characters fit here, and a message can have {most}"
        ));
    }
    match length.saturating_sub(most) {
        0 => None,
        1 => Some("1 character too long to send".into()),
        over => Some(format!("{over} characters too long to send")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_told_and_not_cut() {
        let text = |length: usize| "x".repeat(length);
        assert_eq!(problem(&text(MAX_BODY), None), None);
        let one = problem(&text(MAX_BODY + 1), None).unwrap();
        assert!(one.starts_with("1 character too"));
        // As Android counts: two for each of these.
        let maps = "🗺".repeat(MAX_BODY / 2 + 6);
        assert!(problem(&maps, None).unwrap().starts_with("12 characters"));
        let full = problem(&text(FIELD as usize), None).unwrap();
        assert!(full.contains("first 20000"));
    }

    #[test]
    fn a_reply_that_its_quote_made_longer_can_still_be_edited() {
        let mut chat = aulora_chat::Chat::default();
        chat.open(1);
        chat.reply_to(0);
        chat.edit("x".repeat(MAX_BODY));
        assert!(chat.send());
        let body = &chat.messages().last().unwrap().body;
        assert!(problem(body, None).is_some());
        assert_eq!(problem(body, Some(body)), None);
        assert!(problem(&format!("{body}!"), Some(body)).is_some());
    }
}
