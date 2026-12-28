//! `:smile:` in the composer. The composer decides whether the place is prose: nothing in
//! code or a link is an emoji. `aulora_client_chat::text::prose` tells.
use crate::{Emoji, Support, Tone, data::all, search::search};

/// An unfinished `:code` in front of the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Where the colon stands, in bytes.
    pub start: usize,
    /// Without the colon.
    pub query: String,
}

/// With one letter it would open after every `:D` and `:p`.
const SHORTEST: usize = 2;
/// Longer than any code.
const LONGEST: usize = 80;

fn is_code(text: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b"_+-".contains(&b);
    text.len() <= LONGEST && text.bytes().all(fits)
}

/// Whether a code can begin after this text. In `10:30` and `https:` none does.
fn fresh(before: &str) -> bool {
    let last = before.chars().next_back();
    last.is_none_or(|c| !(c.is_alphanumeric() || ":/_-.".contains(c)))
}

/// Offer [`suggest`] for it. `caret` is a byte position.
pub fn token(text: &str, caret: usize) -> Option<Token> {
    let before = text.get(..caret)?;
    let start = before.rfind(':')?;
    let query = &before[start + 1..];
    (query.len() >= SHORTEST && is_code(query) && fresh(&before[..start])).then(|| Token {
        start,
        query: query.into(),
    })
}

/// The best few for a query. Show [`Emoji::with`] the last skin tone and [`Emoji::code`].
/// The one that a second colon would give comes first.
pub fn suggest(query: &str, support: &Support, limit: usize) -> Vec<&'static Emoji> {
    let mut found = search(query, support);
    if let Some(exact) = named(query).filter(|exact| support.draws(exact)) {
        found.retain(|other| *other != exact);
        found.insert(0, exact);
    }
    found.truncate(limit);
    found
}

/// The emoji with exactly this code, without colons. Also under its name in Unicode, as
/// `thumbs_up`, if no other emoji has that code.
pub fn named(code: &str) -> Option<&'static Emoji> {
    let code = code.to_ascii_lowercase();
    let listed = all()
        .iter()
        .find(|emoji| emoji.codes().any(|own| own == code));
    listed.or_else(|| {
        let mut all = all().iter();
        all.find(|emoji| crate::data::code_of(emoji.name) == code)
    })
}

/// Puts an emoji in place of the bytes from `start` to `caret`. Returns the caret too.
pub fn complete(text: &str, start: usize, caret: usize, emoji: &str) -> (String, usize) {
    let done = format!("{}{emoji}{}", &text[..start], &text[caret..]);
    (done, start + emoji.len())
}

/// Someone has just typed the colon that ends a code: the text with its emoji, and the
/// caret. `None` if there is no such code, and the text stays as it is.
pub fn closed(text: &str, caret: usize, tone: Option<Tone>) -> Option<(String, usize)> {
    let before = text.get(..caret)?.strip_suffix(':')?;
    let start = before.rfind(':')?;
    let code = &before[start + 1..];
    if code.is_empty() || !is_code(code) || !fresh(&before[..start]) {
        return None;
    }
    let emoji = named(code)?.with(tone);
    Some(complete(text, start, caret, &emoji))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_found_where_it_begins() {
        for (text, query) in [
            (":smi", Some("smi")),
            ("well :smi", Some("smi")),
            ("(:tada", Some("tada")),
            ("Ä:+1", None),
            (":s", None),
            (":D", None),
            ("at 10:30", None),
            ("https://x", None),
            ("a: sentence", None),
            ("::smi", None),
            ("👍:smi", Some("smi")),
        ] {
            let found = token(text, text.len()).map(|token| token.query);
            assert_eq!(found.as_deref(), query, "{text}");
        }
        // Only what stands before the caret counts, and never half a letter.
        assert_eq!(token(":smile now", 4).unwrap().query, "smi");
        assert_eq!(token("ä:smi", 1), None);
    }

    #[test]
    fn a_choice_replaces_the_code() {
        let text = "well :smi done";
        let caret = "well :smi".len();
        let token = token(text, caret).unwrap();
        let best = suggest(&token.query, &Support::default(), 5);
        assert_eq!(best.len(), 5);
        assert!(best.iter().any(|emoji| emoji.text == "😄"));
        // As if the second colon was typed, although a search for the word has a dog first.
        for (code, emoji) in [("dog", "🐶"), ("japan", "🗾"), ("tada", "🎉")] {
            let best = suggest(code, &Support::default(), 3);
            assert_eq!(best[0].text, emoji, "{code}");
            assert!(best.len() <= 3 && !best[1..].contains(&best[0]), "{code}");
            assert_eq!(named(code).unwrap().text, emoji);
        }
        let (done, caret) = complete(text, token.start, caret, "😄");
        assert_eq!((done.as_str(), &done[caret..]), ("well 😄 done", " done"));
    }

    #[test]
    fn the_second_colon_is_enough() {
        let done = |text: &str| closed(text, text.len(), Some(Tone::Dark)).map(|done| done.0);
        assert_eq!(done("yes :tada:").as_deref(), Some("yes 🎉"));
        assert_eq!(done(":+1:").as_deref(), Some("👍🏿"));
        assert_eq!(done(":Thumbs_Up:").as_deref(), Some("👍🏿"));
        assert_eq!(done(":thumbsup:").as_deref(), Some("👍🏿"));
        for none in ["at 10:30:", "::", ":nothing_like_it:", "no", "a:b:"] {
            assert_eq!(done(none), None, "{none}");
        }
        let (text, caret) = closed(":tada: x", 6, None).unwrap();
        assert_eq!((text.as_str(), caret), ("🎉 x", "🎉".len()));
    }
}
