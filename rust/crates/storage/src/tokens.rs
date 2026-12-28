//! Splits text into search terms the same way for messages and queries.
use crate::Unicode;
use std::collections::BTreeSet;

/// Raise it whenever this file splits a text differently than before.
pub(crate) const RULES: u32 = 1;
/// Longer words are cut here, in messages and queries alike.
const MAX_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Term {
    pub text: String,
    /// Whether longer words that start with it match too.
    pub prefix: bool,
}

/// Scripts written without spaces. Their words can't be split without a
/// dictionary, so pairs of adjacent characters are indexed instead.
fn unspaced(c: char) -> bool {
    matches!(u32::from(c),
        0x0E00..=0x0EFF      // Thai, Lao
        | 0x1000..=0x109F    // Myanmar
        | 0x1780..=0x17FF    // Khmer
        | 0x3005..=0x3007 | 0x3040..=0x30FF // Kana
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        | 0x2_0000..=0x3_FFFF // Han
    )
}

/// NFKC and lowercase, as in 1.x. Accents stay significant.
fn normalize(unicode: &dyn Unicode, text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let lower = unicode.nfkc(text).to_lowercase();
    // Lowercase picks a final sigma from the word's end, which a prefix lacks.
    unicode.nfkc(&lower.replace('ς', "σ"))
}

/// Calls `each` with every run of characters from one kind of script.
fn runs(unicode: &dyn Unicode, text: &str, mut each: impl FnMut(&[char], bool)) {
    let mut run: Vec<char> = vec![];
    let mut kind = false;
    for c in normalize(unicode, text).chars() {
        // Vowel signs and accents that don't compose belong to their word.
        let word = c.is_alphanumeric() || c == '_' || (!c.is_ascii() && unicode.is_mark(c));
        if word && unspaced(c) == kind {
            run.push(c);
            continue;
        }
        if !run.is_empty() {
            each(&run, kind);
            run.clear();
        }
        if word {
            kind = unspaced(c);
            run.push(c);
        }
    }
    if !run.is_empty() {
        each(&run, kind);
    }
}

/// The distinct words to index.
pub(crate) fn words(unicode: &dyn Unicode, text: &str) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    runs(unicode, text, |run, unspaced| {
        if unspaced {
            words.extend(run.windows(2).map(|pair| pair.iter().collect::<String>()));
            // With the last character alone, every character starts a word.
            words.extend(run.last().map(char::to_string));
        } else {
            words.insert(run.iter().take(MAX_CHARS).collect());
        }
    });
    words
}

/// The terms a message must all contain.
pub(crate) fn query(unicode: &dyn Unicode, text: &str) -> BTreeSet<Term> {
    let mut terms = BTreeSet::new();
    runs(unicode, text, |run, unspaced| {
        if unspaced && run.len() > 1 {
            terms.extend(run.windows(2).map(|pair| Term {
                text: pair.iter().collect(),
                prefix: false,
            }));
        } else {
            terms.insert(Term {
                text: run.iter().take(MAX_CHARS).collect(),
                // One letter would match most of the index, as in 1.x.
                prefix: unspaced || run.len() > 1,
            });
        }
    });
    terms
}

/// Whether a text has every word that is sought, by the rules of [`Store::search`]. For a text
/// that can be newer than the index.
///
/// [`Store::search`]: crate::Store::search
pub fn matches(unicode: &dyn Unicode, text: &str, sought: &str) -> bool {
    let words = words(unicode, text);
    query(unicode, sought).iter().all(|term| {
        let longer = |word: &String| term.prefix && word.starts_with(&term.text);
        words.contains(&term.text) || words.iter().any(longer)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UnicodeTables;

    fn list(text: &str) -> Vec<String> {
        words(&UnicodeTables, text).into_iter().collect()
    }

    fn found(text: &str, sought: &str) -> bool {
        matches(&UnicodeTables, text, sought)
    }

    #[test]
    fn words_are_normalized_and_distinct() {
        assert_eq!(
            list("Hello, HELLO snake_case x2!"),
            ["hello", "snake_case", "x2"]
        );
        // Full-width letters, a ligature and a decomposed accent.
        assert_eq!(list("ＡＢＣ ﬁle cafe\u{301}"), ["abc", "café", "file"]);
        assert!(!found("café", "cafe"));
        assert!(found("ΟΔΥΣΣΕΥΣ", "οδυσσευς") && found("οδυσσευς πάει", "ΟΔΥΣ"));
        // Vowel signs stay inside a Hindi word.
        assert_eq!(list("हिन्दी").len(), 1);
        assert!(list(" ,.! ").is_empty() && query(&UnicodeTables, "…").is_empty());
        assert_eq!(list(&"a".repeat(5000)), ["a".repeat(MAX_CHARS)]);
        assert!(found(&"a".repeat(5000), &"a".repeat(4000)));
    }

    #[test]
    fn unspaced_scripts_match_inside_a_sentence() {
        let text = "明日は東京タワーに行きます ok";
        for sought in ["東京", "東京タワー", "京", "す", "ok 東京"] {
            assert!(found(text, sought), "{sought}");
        }
        assert!(!found(text, "大阪") && !found(text, "京東"));
    }

    #[test]
    fn single_letters_match_whole_words_only() {
        assert!(found("plan b", "b") && !found("plan better", "b"));
        assert!(found("plan better", "be pl"));
    }
}
