//! Finds emojis while someone types.
use crate::{
    Emoji, Support,
    data::{all, code_of, find, folded},
};
use std::sync::OnceLock;

/// The words that someone typed. `+1` and `-1` stay whole.
fn typed(query: &str) -> Vec<String> {
    let query = folded(query);
    let mut words = vec![];
    let apart = |c: char| c.is_whitespace() || "_:,./".contains(c);
    for part in query.split(apart).filter(|part| !part.is_empty()) {
        let signed = part.starts_with(['+', '-']) && part[1..].bytes().all(|b| b.is_ascii_digit());
        if signed && part.len() > 1 {
            words.push(part.to_owned());
        } else {
            let pieces = part.split(|c: char| !c.is_alphanumeric());
            words.extend(pieces.filter(|word| !word.is_empty()).map(str::to_owned));
        }
    }
    words
}

/// What each emoji is compared by.
struct Entry {
    name: String,
    codes: Vec<String>,
    region: Option<String>,
}

fn entries() -> &'static [Entry] {
    static ENTRIES: OnceLock<Vec<Entry>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let entry = |emoji: &Emoji| Entry {
            name: folded(emoji.name),
            codes: emoji.codes().collect(),
            region: emoji.region(),
        };
        all().iter().map(entry).collect()
    })
}

/// How well one typed word fits, the lowest best. `None` if it doesn't.
fn fit(word: &str, emoji: &Emoji, entry: &Entry) -> Option<u32> {
    let rank = |text: &str, whole: u32, start: u32| match text.strip_prefix(word) {
        Some("") => Some(whole),
        Some(_) => Some(start),
        None => None,
    };
    let name = entry.name.split(|c: char| !c.is_alphanumeric());
    let codes = entry.codes.iter().flat_map(|code| {
        // `+1` is one word, and `thumbs_up` two.
        std::iter::once(code.as_str()).chain(code.split('_'))
    });
    let region = entry.region.iter().filter(|region| *region == word);
    name.filter_map(|text| rank(text, 1, 3))
        .chain(codes.filter_map(|text| rank(text, 1, 3)))
        .chain(emoji.words.split(' ').filter_map(|text| rank(text, 2, 5)))
        .chain(region.map(|_| 4))
        .min()
}

/// Every emoji that has all of the words, or words that begin like them. The best come
/// first, and those that fit as well as each other in the order of Unicode. An emoji finds
/// itself, in any skin tone. Nothing typed finds nothing.
pub fn search(query: &str, support: &Support) -> Vec<&'static Emoji> {
    if let Some(found) = find(query.trim()) {
        return vec![found.emoji];
    }
    let words = typed(query);
    if words.is_empty() {
        return vec![];
    }
    let whole = words.join("_");
    let mut found: Vec<(u32, &'static Emoji)> = all()
        .iter()
        .zip(entries())
        .filter(|(emoji, _)| support.draws(emoji))
        .filter_map(|(emoji, entry)| {
            // `smile` is a code of one, and a word of many.
            if entry.codes.contains(&whole) {
                return Some((0, emoji));
            }
            let mut rank = 1;
            for word in &words {
                rank += fit(word, emoji, entry)?;
            }
            // A name of exactly these words, before longer ones with them. The names of
            // flags are "flag: Japan".
            let name = code_of(emoji.name);
            if name == whole || name.strip_prefix("flag_") == Some(whole.as_str()) {
                rank = 1;
            }
            Some((rank, emoji))
        })
        .collect();
    // Keeps the order of those with the same rank.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(query: &str, count: usize) -> Vec<&'static str> {
        let found = search(query, &Support::default());
        found.iter().take(count).map(|emoji| emoji.text).collect()
    }

    #[test]
    fn the_obvious_emoji_comes_first() {
        for (query, emoji) in [
            ("smile", "😄"),
            (":smile:", "😄"),
            ("+1", "👍"),
            ("-1", "👎"),
            ("thumbs up", "👍"),
            ("thumbs_up", "👍"),
            ("  Thumbs   UP ", "👍"),
            ("tada", "🎉"),
            ("party pop", "🎉"),
            ("fire", "🔥"),
            ("rocket", "🚀"),
            ("coffee", "☕"),
            ("100", "💯"),
            ("eyes", "👀"),
            ("japan", "🇯🇵"),
            ("de", "🇩🇪"),
            ("cote d'ivoire", "🇨🇮"),
            ("Côte d’Ivoire", "🇨🇮"),
            ("pinata", "🪅"),
            ("woman technologist", "👩‍💻"),
            ("cracking", "🫫"),
            ("👍🏽", "👍"),
        ] {
            assert_eq!(first(query, 1), [emoji], "{query}");
        }
    }

    #[test]
    fn every_word_counts_and_can_be_unfinished() {
        // Each letter keeps the emoji that the word is about.
        for query in ["ro", "roc", "rock", "rocke", "rocket"] {
            assert!(first(query, 60).contains(&"🚀"), "{query}");
        }
        assert!(first("lau", 20).contains(&"😂"));
        assert!(first("cat heart", 5).contains(&"😻"));
        assert!(first("hea cat", 5).contains(&"😻"));
        assert!(!first("cat heart", 5000).contains(&"❤️"));
        for nothing in ["", "  ", ":", "zzzz", "cat zzzz"] {
            assert!(first(nothing, 1).is_empty(), "{nothing}");
        }
    }

    #[test]
    fn what_a_device_cant_draw_isnt_found() {
        let support = Support::probe(|_| false);
        assert!(search("cracking", &support).is_empty());
        assert!(!search("grinning", &support).is_empty());
    }
}
