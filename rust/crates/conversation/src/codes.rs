//! `:smile:` while someone writes. The codes are those of `aulora-client-emoji`. This adds what
//! that crate can't know: nothing in code, a quote or a link is an emoji. Positions are in
//! bytes, as for names.

use aulora_client_chat::text::prose;
use aulora_client_emoji::{Support, Tone, shortcode, spoken};

pub use aulora_client_emoji::shortcode::Token;

/// An emoji to offer for a code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// What to draw, and what [`complete`] puts into the text. It has the skin tone.
    pub sign: String,
    /// Without its colons.
    pub code: String,
    /// For a screen reader.
    pub name: String,
}

/// Whether the colon at `start` is one that somebody means. A backtick that is left in the
/// prose begins code that nobody has ended yet.
fn is_prose(before: &str, start: usize) -> bool {
    let told = prose(before);
    told.as_bytes().get(start) == Some(&b':') && !told[..start].contains('`')
}

/// `:-P` is a face, and Enter after it sends the message. Only `:-1` is a code.
fn is_face(query: &str) -> bool {
    query.starts_with('-') && query != "-1"
}

/// An unfinished `:smi` in front of the caret.
pub fn token(text: &str, caret: usize) -> Option<Token> {
    let token = shortcode::token(text, caret)?;
    let meant = is_prose(&text[..caret], token.start) && !is_face(&token.query);
    meant.then_some(token)
}

/// The best few for it, at most `limit`.
pub fn offers(token: &Token, support: &Support, tone: Option<Tone>, limit: usize) -> Vec<Code> {
    let found = shortcode::suggest(&token.query, support, limit).into_iter();
    let offers = found.map(|emoji| {
        let sign = emoji.with(tone.filter(|_| support.draws_tones(emoji)));
        Code {
            code: emoji.code(),
            name: spoken(&sign),
            sign,
        }
    });
    offers.collect()
}

/// Puts the chosen [`Code::sign`] in place of the token. Returns the caret too.
pub fn complete(text: &str, caret: usize, token: &Token, sign: &str) -> (String, usize) {
    shortcode::complete(text, token.start, caret, sign)
}

/// Call it right after someone has typed a colon. If that ends a code, this is the text with
/// its emoji, and the caret.
pub fn closed(text: &str, caret: usize, tone: Option<Tone>) -> Option<(String, usize)> {
    let before = text.get(..caret)?;
    let start = before.strip_suffix(':')?.rfind(':')?;
    if !is_prose(before, start) {
        return None;
    }
    shortcode::closed(text, caret, tone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_offered_and_taken() {
        let text = "well :thumbsu and more";
        let caret = "well :thumbsu".len();
        let found = token(text, caret).unwrap();
        let tone = Some(Tone::ALL[2]);
        let offers = offers(&found, &Support::default(), tone, 3);
        assert!(!offers.is_empty() && offers.len() <= 3);
        let first = &offers[0];
        assert_eq!(first.sign, "👍🏽");
        assert_eq!(first.name, "thumbs up, medium skin tone");
        let (done, caret) = complete(text, caret, &found, &first.sign);
        assert_eq!(done, "well 👍🏽 and more");
        assert_eq!(&done[..caret], "well 👍🏽");
    }

    #[test]
    fn nothing_in_code_or_a_link_is_an_emoji() {
        for text in ["```\n:tada", "https://example.org/:tada", "10:30"] {
            assert_eq!(token(text, text.len()), None, "{text}");
        }
        assert_eq!(closed("so :tada:", 9, None), Some(("so 🎉".into(), 7)));
        let fenced = "```\n:tada:";
        assert_eq!(closed(fenced, fenced.len(), None), None);
        assert_eq!(closed("no :such_code_at_all:", 21, None), None);
        // Code that isn't ended yet, and code that is.
        for text in ["so `:tada", "so ``a` :tada", "`a` and `b :tada"] {
            assert_eq!(token(text, text.len()), None, "{text}");
        }
        assert_eq!(closed("so `:x:", 7, None), None);
        assert_eq!(closed("`a` :x:", 7, None), Some(("`a` ❌".into(), 7)));
        // It ends behind the caret.
        assert_eq!(closed("`:x:`", 4, None), None);
        // A caret that is nowhere.
        assert_eq!(closed("🎉", 2, None), None);
    }

    #[test]
    fn a_face_stays_a_face() {
        for text in ["see you :-P", ":-D", ":-)", ":-/"] {
            assert_eq!(token(text, text.len()), None, "{text}");
        }
        assert_eq!(token("no :-1", 6).unwrap().query, "-1");
        assert_eq!(closed("no :-1:", 7, None), Some(("no 👎".into(), 7)));
    }
}
