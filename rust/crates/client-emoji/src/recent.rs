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
/// Of the stored text. A later one can add lines, and this one skips them.
const FORMAT: &str = "1";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    /// For every emoji that takes one, until someone chooses another.
    pub tone: Option<Tone>,
    emojis: Vec<String>,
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
        let emojis = lines.next().unwrap_or("").split(' ');
        for emoji in emojis.filter(|emoji| is_valid(emoji)).take(MAX) {
            if !recent.emojis.iter().any(|other| other == emoji) {
                recent.emojis.push(emoji.to_owned());
            }
        }
        recent
    }

    pub fn to_text(&self) -> String {
        let place = |tone: Tone| Tone::ALL.iter().position(|one| *one == tone);
        let tone = self.tone.and_then(place).map_or(0, |place| place + 1);
        format!("{FORMAT}\n{tone}\n{}", self.emojis.join(" "))
    }

    /// Call it for each emoji that someone sends or reacts with, and store the text. With
    /// several windows, read the stored one again first.
    pub fn used(&mut self, emoji: &str) {
        if is_valid(emoji) {
            self.emojis.retain(|other| other != emoji);
            self.emojis.insert(0, emoji.to_owned());
            self.emojis.truncate(MAX);
        }
    }

    /// The last one first.
    pub fn emojis(&self) -> &[String] {
        &self.emojis
    }

    /// This many to choose from beside a message, filled up with [`FIRST`]. Six are always
    /// there. [`spoken`](crate::spoken) has the names of all, once the list is loaded.
    pub fn quick(&self, count: usize) -> Vec<&str> {
        let first = FIRST.iter().map(|(emoji, _)| *emoji);
        let mut quick: Vec<&str> = vec![];
        for emoji in self.emojis.iter().map(String::as_str).chain(first) {
            if quick.len() < count && !quick.contains(&emoji) {
                quick.push(emoji);
            }
        }
        quick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spoken;

    #[test]
    fn the_last_one_comes_first_and_the_oldest_goes() {
        let mut recent = Recent::default();
        for n in 0..MAX + 5 {
            recent.used(crate::all()[n].text);
        }
        assert_eq!(recent.emojis().len(), MAX);
        assert_eq!(recent.emojis()[0], crate::all()[MAX + 4].text);
        recent.used(crate::all()[10].text);
        assert_eq!(recent.emojis().len(), MAX);
        assert_eq!(recent.emojis()[0], crate::all()[10].text);
        for odd in ["", "a b", "a\nb", &"x".repeat(65)] {
            recent.used(odd);
        }
        assert_eq!(recent.emojis()[0], crate::all()[10].text);
    }

    #[test]
    fn it_comes_back_from_its_text() {
        let mut recent = Recent::default();
        assert_eq!(Recent::from_text(Some(&recent.to_text())), recent);
        recent.tone = Some(Tone::MediumDark);
        recent.used("👍🏾");
        recent.used("🧑🏾‍🤝‍🧑🏾");
        assert_eq!(Recent::from_text(Some(&recent.to_text())), recent);
        // A later version may have more to say.
        let later = format!("{}\nmore", recent.to_text());
        assert_eq!(Recent::from_text(Some(&later)), recent);
        for odd in [None, Some(""), Some("2\n1\n👍"), Some("nonsense")] {
            assert_eq!(Recent::from_text(odd), Recent::default(), "{odd:?}");
        }
        let odd = Recent::from_text(Some("1\n9\n👍  👍 a\tb 🎉"));
        assert_eq!(odd.tone, None);
        assert_eq!(odd.emojis(), ["👍", "🎉"]);
    }

    #[test]
    fn a_few_are_always_there() {
        let mut recent = Recent::default();
        let first: Vec<&str> = FIRST.iter().map(|(emoji, _)| *emoji).collect();
        assert_eq!(recent.quick(6), first);
        recent.used("🎉");
        recent.used("🚀");
        assert_eq!(recent.quick(4), ["🚀", "🎉", "👍", "❤️"]);
        for (emoji, name) in FIRST {
            assert_eq!(spoken(emoji), name);
        }
    }
}
