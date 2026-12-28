//! What someone used last on this device, and their skin tone. Each account has its own:
//! keep it in the account's store, under [`SETTING`].
use crate::Tone;

/// The name for `Store::setting` and `Store::save_setting`.
pub const SETTING: &str = "emoji";
/// Two or three rows, so that it stays a shortcut.
pub const MAX: usize = 24;
/// What to offer to someone who hasn't used any, with the names for a screen reader.
pub const FIRST: [(&str, &str); 6] = [
    ("👍", "thumbs up"),
    ("❤️", "red heart"),
    ("😂", "face with tears of joy"),
    ("🎉", "party popper"),
    ("👀", "eyes"),
    ("✅", "check mark button"),
];
/// Of the stored text: this number, the tone, and a line for each emoji with its name.
const FORMAT: &str = "1";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    /// For every emoji that takes one, until someone chooses another.
    pub tone: Option<Tone>,
    emojis: Vec<Used>,
}

/// The name is kept too, because the list that has it may not be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Used {
    emoji: String,
    name: String,
}

/// What the server takes as a reaction.
fn is_valid(emoji: &str) -> bool {
    let odd = |c: char| c.is_whitespace() || c.is_control();
    (1..=64).contains(&emoji.len()) && !emoji.contains(odd)
}

impl Recent {
    /// From the stored text. Nothing, and what this version can't read, is a new start.
    pub fn from_text(text: Option<&str>) -> Self {
        let mut lines = text.unwrap_or("").lines();
        if lines.next() != Some(FORMAT) {
            return Self::default();
        }
        let tone = lines.next().and_then(|line| line.parse::<usize>().ok());
        let tone = tone.and_then(|place| Tone::ALL.get(place.checked_sub(1)?).copied());
        let mut recent = Self {
            tone,
            emojis: vec![],
        };
        // The oldest first, so that the last one ends in front.
        let used: Vec<&str> = lines.take(MAX).collect();
        for line in used.into_iter().rev() {
            let (emoji, name) = line.split_once(' ').unwrap_or((line, ""));
            recent.used(emoji, name);
        }
        recent
    }

    pub fn to_text(&self) -> String {
        let place = |tone: Tone| Tone::ALL.iter().position(|one| *one == tone);
        let tone = self.tone.and_then(place).map_or(0, |place| place + 1);
        let mut text = format!("{FORMAT}\n{tone}");
        for Used { emoji, name } in &self.emojis {
            text.push_str(&format!("\n{emoji} {name}"));
        }
        text
    }

    /// Call it for each emoji that someone sends or reacts with, and store the text. With
    /// several windows, read the stored one again first.
    ///
    /// `name` is what a screen reader says, [`Cell::spoken`](crate::Cell::spoken) or what
    /// [`quick`](Self::quick) gave. It can be empty, for a tap on the reaction of someone
    /// else before the list is loaded. Then the name from before stays.
    pub fn used(&mut self, emoji: &str, name: &str) {
        if !is_valid(emoji) {
            return;
        }
        let before = self.emojis.iter().position(|used| used.emoji == emoji);
        let before = before.map(|place| self.emojis.remove(place).name);
        let mut name = name.replace(char::is_control, " ").trim().to_owned();
        if name.is_empty() {
            let first = FIRST.iter().find(|(first, _)| *first == emoji);
            let known = before.or(first.map(|(_, name)| (*name).to_owned()));
            name = known.unwrap_or_default();
        }
        let emoji = emoji.to_owned();
        self.emojis.insert(0, Used { emoji, name });
        self.emojis.truncate(MAX);
    }

    /// The last one first.
    pub fn emojis(&self) -> Vec<&str> {
        self.emojis.iter().map(|used| used.emoji.as_str()).collect()
    }

    /// This many to choose from beside a message, each with its name for a screen reader,
    /// filled up with [`FIRST`]. Six are always there. Without a known name it is the emoji
    /// itself, and most screen readers have a word for that.
    pub fn quick(&self, count: usize) -> Vec<(&str, &str)> {
        let own = self.emojis.iter().map(|Used { emoji, name }| {
            let name = if name.is_empty() { emoji } else { name };
            (emoji.as_str(), name.as_str())
        });
        let mut quick: Vec<(&str, &str)> = vec![];
        for (emoji, name) in own.chain(FIRST) {
            if quick.len() < count && !quick.iter().any(|(other, _)| *other == emoji) {
                quick.push((emoji, name));
            }
        }
        quick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spoken;

    fn using(recent: &mut Recent, emoji: &str) {
        recent.used(emoji, &spoken(emoji));
    }

    #[test]
    fn the_last_one_comes_first_and_the_oldest_goes() {
        let mut recent = Recent::default();
        for n in 0..MAX + 5 {
            using(&mut recent, crate::all()[n].text);
        }
        assert_eq!(recent.emojis().len(), MAX);
        assert_eq!(recent.emojis()[0], crate::all()[MAX + 4].text);
        using(&mut recent, crate::all()[10].text);
        assert_eq!(recent.emojis().len(), MAX);
        assert_eq!(recent.emojis()[0], crate::all()[10].text);
        for odd in ["", "a b", "a\nb", &"x".repeat(65)] {
            recent.used(odd, "odd");
        }
        assert_eq!(recent.emojis()[0], crate::all()[10].text);
    }

    #[test]
    fn it_comes_back_from_its_text() {
        let mut recent = Recent::default();
        assert_eq!(Recent::from_text(Some(&recent.to_text())), recent);
        recent.tone = Some(Tone::MediumDark);
        using(&mut recent, "👍🏾");
        using(&mut recent, "🧑🏾‍🤝‍🧑🏾");
        recent.used("🫪", "two\nlines");
        recent.used("🚀", "");
        assert_eq!(recent.emojis().len(), 4);
        assert_eq!(Recent::from_text(Some(&recent.to_text())), recent);
        for odd in [None, Some(""), Some("2\n1\n👍"), Some("nonsense")] {
            assert_eq!(Recent::from_text(odd), Recent::default(), "{odd:?}");
        }
        let odd = Recent::from_text(Some("1\n9\n👍 thumbs up\n\n👍\na\tb\n🎉"));
        assert_eq!(odd.tone, None);
        assert_eq!(odd.emojis(), ["👍", "🎉"]);
        assert_eq!(odd.quick(1), [("👍", "thumbs up")]);
    }

    /// The store takes 16 KiB for each setting.
    #[test]
    fn the_longest_emojis_fit_into_a_setting() {
        let mut every: Vec<&str> = crate::all().iter().map(|emoji| emoji.text).collect();
        every.sort_by_key(|text| std::cmp::Reverse(text.len() + spoken(text).len()));
        let mut recent = Recent::default();
        for emoji in every.into_iter().take(MAX) {
            using(&mut recent, emoji);
        }
        assert!(recent.to_text().len() < 8 * 1024);
    }

    #[test]
    fn a_few_are_always_there_with_their_names() {
        let mut recent = Recent::default();
        assert_eq!(recent.quick(6), FIRST);
        using(&mut recent, "🎉");
        using(&mut recent, "👍🏽");
        let own = [
            ("👍🏽", "thumbs up, medium skin tone"),
            ("🎉", "party popper"),
        ];
        let filled = [own[0], own[1], FIRST[0], FIRST[1]];
        assert_eq!(recent.quick(4), filled);
        for (emoji, name) in FIRST {
            assert_eq!(spoken(emoji), name);
        }
        // Used again, before the list with the names is there.
        recent.used("👍🏽", "");
        recent.used("👀", "");
        recent.used("🚀", "");
        let last = [("🚀", "🚀"), ("👀", "eyes"), own[0]];
        assert_eq!(recent.quick(3), last);
        recent.used("🚀", "rocket");
        assert_eq!(recent.quick(1), [("🚀", "rocket")]);
    }
}
