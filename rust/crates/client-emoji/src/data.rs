//! The list. `data/generate.py` writes it from the files of Unicode, and stops if the
//! rules for skin tones here wouldn't give every emoji.
use crate::Tone;
use std::{collections::HashMap, sync::OnceLock};

/// One emoji in each line: itself, its name, more words to search for, its codes, since
/// when it exists, and how it takes skin tones. The fields are separated by tabs.
static TEXT: &str = include_str!("emoji.txt");
/// Asks for a picture instead of a letter.
const AS_PICTURE: char = '\u{fe0f}';

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Smileys,
    People,
    Animals,
    Food,
    Travel,
    Activities,
    Objects,
    Symbols,
    Flags,
}

impl Group {
    /// In the order of Unicode, which is that of the list too.
    pub const ALL: [Self; 9] = [
        Self::Smileys,
        Self::People,
        Self::Animals,
        Self::Food,
        Self::Travel,
        Self::Activities,
        Self::Objects,
        Self::Symbols,
        Self::Flags,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smileys => "Smileys and emotions",
            Self::People => "People and body",
            Self::Animals => "Animals and nature",
            Self::Food => "Food and drink",
            Self::Travel => "Travel and places",
            Self::Activities => "Activities",
            Self::Objects => "Objects",
            Self::Symbols => "Symbols",
            Self::Flags => "Flags",
        }
    }

    /// For the button that leads to the group.
    pub fn sample(self) -> &'static str {
        match self {
            Self::Smileys => "😀",
            Self::People => "👋",
            Self::Animals => "🐻",
            Self::Food => "🍔",
            Self::Travel => "🚗",
            Self::Activities => "⚽",
            Self::Objects => "💡",
            Self::Symbols => "🔣",
            Self::Flags => "🏁",
        }
    }
}

/// A release of Unicode's emojis. Zero is everything up to 5.0 from 2017, which each
/// device that runs Aulora has.
pub(crate) type Since = u8;

/// How an emoji takes skin tones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tones {
    None,
    /// One for all of it. For two people who differ, some have another sequence.
    One {
        since: Since,
        pair: Option<(&'static str, Since)>,
    },
    /// Always one for each of two people.
    Two {
        since: Since,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Emoji {
    /// Exactly as Unicode wants it to be sent, without a skin tone.
    pub text: &'static str,
    pub name: &'static str,
    pub group: Group,
    pub(crate) words: &'static str,
    codes: &'static str,
    pub(crate) since: Since,
    pub(crate) tones: Tones,
}

impl PartialEq for Emoji {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}
impl Eq for Emoji {}

/// After the first person, in place of the mark if one follows there.
fn toned(text: &str, tone: Tone) -> String {
    let mut rest = text.chars();
    let mut done: String = rest.next().into_iter().collect();
    done.push(tone.mark());
    let rest = rest.as_str();
    done.push_str(rest.strip_prefix(AS_PICTURE).unwrap_or(rest));
    done
}

/// The second person is always the last character.
fn both(pair: &str, first: Tone, second: Tone) -> String {
    let mut done = toned(pair, first);
    done.push(second.mark());
    done
}

impl Emoji {
    pub fn has_tones(&self) -> bool {
        self.tones != Tones::None
    }

    /// Whether it shows two people who can have different tones.
    pub fn has_two(&self) -> bool {
        matches!(
            self.tones,
            Tones::Two { .. } | Tones::One { pair: Some(_), .. }
        )
    }

    /// With this skin tone, or as it is if it takes none.
    pub fn with(&self, tone: Option<Tone>) -> String {
        match (tone, self.tones) {
            (Some(tone), Tones::One { .. }) => toned(self.text, tone),
            (Some(tone), Tones::Two { .. }) => both(self.text, tone, tone),
            _ => self.text.to_owned(),
        }
    }

    /// Two people with a tone each. `None` if it doesn't show two.
    pub fn with_two(&self, first: Tone, second: Tone) -> Option<String> {
        match self.tones {
            Tones::Two { .. } => Some(both(self.text, first, second)),
            Tones::One { pair: Some(_), .. } if first == second => Some(self.with(Some(first))),
            Tones::One {
                pair: Some((pair, _)),
                ..
            } => Some(both(pair, first, second)),
            _ => None,
        }
    }

    /// What people type between colons, the usual one first.
    pub fn codes(&self) -> impl Iterator<Item = String> {
        self.codes.split(' ').map(|code| match code {
            "=" => code_of(self.name),
            code => code.to_owned(),
        })
    }

    /// The usual one, without its colons.
    pub fn code(&self) -> String {
        self.codes().next().unwrap_or_default()
    }

    /// `de` for the flag of Germany.
    pub(crate) fn region(&self) -> Option<String> {
        let letter = |c: char| {
            let place = u32::from(c).checked_sub(0x1f1e6).filter(|n| *n < 26)?;
            char::from_u32(u32::from('a') + place)
        };
        self.text.chars().map(letter).collect()
    }
}

/// Lowercase and without accents.
pub(crate) fn folded(text: &str) -> String {
    let plain = |c: char| match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    };
    let kept = |c: &char| !matches!(c, '\'' | '’');
    let lower = text.chars().flat_map(char::to_lowercase);
    lower.filter(kept).map(plain).collect()
}

/// `thumbs_up` for the name "thumbs up".
pub(crate) fn code_of(name: &str) -> String {
    // The generator keeps the letters on both sides of an apostrophe apart.
    let name = name.replace(['\'', '’'], " ");
    let folded = folded(&name);
    let words = folded.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    words.join("_")
}

fn since(letter: &str) -> Since {
    letter.bytes().next().map_or(0, |letter| letter - b'a')
}

fn tones(rule: &'static str) -> Tones {
    let Some(kind) = rule.chars().next() else {
        return Tones::None;
    };
    let rest = &rule[kind.len_utf8()..];
    if kind == '2' {
        return Tones::Two { since: since(rest) };
    }
    let (own, pair) = rest.split_once(' ').unwrap_or((rest, ""));
    let end = pair
        .trim_end_matches(|c: char| c.is_ascii_lowercase())
        .len();
    Tones::One {
        since: since(own),
        pair: (!pair.is_empty()).then(|| (&pair[..end], since(&pair[end..]))),
    }
}

fn parsed() -> Vec<Emoji> {
    let mut groups = Group::ALL.into_iter();
    let mut group = Group::Smileys;
    let mut all = Vec::with_capacity(2_000);
    for line in TEXT.lines() {
        if line.starts_with('@') {
            continue;
        }
        // `#️⃣` begins with the same character, and has fields.
        if line.starts_with('#') && !line.contains('\t') {
            group = groups.next().unwrap_or(group);
            continue;
        }
        let mut fields = line.split('\t');
        let mut next = || fields.next().unwrap_or("");
        all.push(Emoji {
            text: next(),
            name: next(),
            group,
            words: next(),
            codes: next(),
            since: since(next()),
            tones: tones(next()),
        });
    }
    all
}

/// Every emoji in the order of Unicode, without skin tones.
pub fn all() -> &'static [Emoji] {
    static ALL: OnceLock<Vec<Emoji>> = OnceLock::new();
    ALL.get_or_init(parsed)
}

/// Without tones and marks, so that every spelling is the same.
fn key(text: &str) -> String {
    let kept = |c: &char| *c != AS_PICTURE && Tone::of(*c).is_none();
    text.chars().filter(kept).collect()
}

/// An emoji from a message, and its skin tones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub emoji: &'static Emoji,
    /// Two if it shows two people who have one each.
    pub tones: Vec<Tone>,
}

/// Looks up what stands on a reaction. `None` for text that isn't one emoji of this list,
/// for example a newer one.
pub fn find(text: &str) -> Option<Found> {
    static PLACES: OnceLock<HashMap<String, usize>> = OnceLock::new();
    let places = PLACES.get_or_init(|| {
        let mut places = HashMap::new();
        for (place, emoji) in all().iter().enumerate() {
            places.insert(key(emoji.text), place);
            if let Tones::One {
                pair: Some((pair, _)),
                ..
            } = emoji.tones
            {
                places.insert(key(pair), place);
            }
        }
        places
    });
    Some(Found {
        emoji: &all()[*places.get(&key(text))?],
        tones: text.chars().filter_map(Tone::of).collect(),
    })
}

/// What a screen reader says for an emoji: `thumbs up, medium skin tone`. A text that
/// isn't in the list is said as it is.
pub fn spoken(text: &str) -> String {
    let Some(Found { emoji, tones }) = find(text) else {
        return text.to_owned();
    };
    let name = emoji.name;
    match tones[..] {
        [first, second, ..] if first != second => {
            let (first, second) = (first.name(), second.name());
            format!("{name}, {first} and {second} skin tones")
        }
        [tone, ..] => format!("{name}, {} skin tone", tone.name()),
        [] => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn one(text: &str) -> &'static Emoji {
        find(text).unwrap_or_else(|| panic!("{text}")).emoji
    }

    #[test]
    fn the_list_is_that_of_unicode_18() {
        assert_eq!(all().len(), 1923);
        let mut every = HashSet::new();
        for emoji in all() {
            assert!(every.insert(emoji.with(None)), "{}", emoji.name);
            for first in Tone::ALL {
                every.insert(emoji.with(Some(first)));
                for second in Tone::ALL {
                    every.extend(emoji.with_two(first, second));
                }
            }
        }
        // As many as emoji-test.txt has. The generator compares each one.
        assert_eq!(every.len(), 3963);
        for text in every {
            assert!(!find(&text).unwrap().emoji.name.is_empty());
        }
        let mut groups: Vec<Group> = all().iter().map(|emoji| emoji.group).collect();
        groups.dedup();
        assert_eq!(groups, Group::ALL);
        for group in Group::ALL {
            assert_eq!(one(group.sample()).text, group.sample());
        }
    }

    #[test]
    fn tones_go_where_unicode_wants_them() {
        let medium = Some(Tone::Medium);
        assert_eq!(one("👍").with(medium), "👍🏽");
        // The mark goes when a tone comes.
        assert_eq!(one("✌️").with(medium), "✌🏽");
        assert_eq!(one("🕵️‍♂️").with(medium), "🕵🏽‍♂️");
        assert_eq!(one("😀").with(medium), "😀");
        assert_eq!(one("👭").with(medium), "👭🏽");
        assert_eq!(one("🧑‍🤝‍🧑").with(medium), "🧑🏽‍🤝‍🧑🏽");
        let mixed = |text| one(text).with_two(Tone::Light, Tone::Dark);
        assert_eq!(mixed("🤝").unwrap(), "🫱🏻‍🫲🏿");
        assert_eq!(mixed("👭").unwrap(), "👩🏻‍🤝‍👩🏿");
        assert_eq!(mixed("👩‍❤️‍👨").unwrap(), "👩🏻‍❤️‍👨🏿");
        assert_eq!(mixed("👍"), None);
        let same = one("👭").with_two(Tone::Dark, Tone::Dark);
        assert_eq!(same.unwrap(), "👭🏿");
    }

    #[test]
    fn reactions_are_said_by_name() {
        assert_eq!(spoken("👍"), "thumbs up");
        assert_eq!(spoken("👍🏽"), "thumbs up, medium skin tone");
        assert_eq!(spoken("🫱🏻‍🫲🏿"), "handshake, light and dark skin tones");
        assert_eq!(spoken("🇯🇵"), "flag: Japan");
        // As some keyboards write it, without the mark.
        assert_eq!(spoken("❤"), "red heart");
        assert_eq!(spoken("lgtm"), "lgtm");
    }

    /// Reactions from 1.x and new ones have to be the same text to be counted together.
    #[test]
    fn the_emojis_of_1x_are_written_the_same() {
        let picker = include_str!("../../../../apps/web/src/components/chat/EmojiPicker.tsx");
        let list = picker.split("EMOJI_SET = [").nth(1).unwrap();
        let list = list.split(']').next().unwrap();
        let old: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        assert_eq!(old.len(), 32);
        for text in old {
            assert_eq!(one(text).text, text);
        }
    }

    #[test]
    fn a_code_means_one_emoji() {
        let mut seen = HashSet::new();
        for emoji in all() {
            assert!(emoji.codes().count() > 0);
            for code in emoji.codes() {
                let fits = |b: u8| b.is_ascii_alphanumeric() || b"_+-".contains(&b);
                assert!(!code.is_empty() && code.bytes().all(fits), "{code}");
                assert!(seen.insert(code.clone()), "{code}");
            }
        }
        assert_eq!(one("👍").code(), "+1");
        assert_eq!(one("🫫").code(), "cracking_face");
        assert_eq!(one("🇩🇪").region().as_deref(), Some("de"));
        assert_eq!(one("🏁").region(), None);
    }
}
