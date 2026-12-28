//! Which emojis a device can draw.
use crate::{
    Emoji, Group, Tone,
    data::{Since, Tones, all},
};

/// Older devices show an empty box for a new emoji, or fall apart into several pictures.
/// Those are left out. [`Support::default`] leaves out nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Support {
    /// One bit for each release.
    single: u32,
    joined: u32,
    toned: u32,
    paired: u32,
    countries: bool,
    regions: bool,
}

impl Default for Support {
    fn default() -> Self {
        Self {
            single: u32::MAX,
            joined: u32::MAX,
            toned: u32::MAX,
            paired: u32::MAX,
            countries: true,
            regions: true,
        }
    }
}

/// Several emojis that are drawn as one.
fn is_joined(emoji: &Emoji) -> bool {
    emoji.text.contains('\u{200d}')
}

fn has(bits: u32, since: Since) -> bool {
    since == 0 || bits & (1 << since) != 0
}

impl Support {
    /// Asks for one emoji of each kind and release, some thirty in all. `draws` has to
    /// say no to an empty box, and to anything that is wider than `😀`: then the parts
    /// stand side by side. Ask once for each start of the app, because an update of the
    /// system can bring new ones.
    pub fn probe(mut draws: impl FnMut(&str) -> bool) -> Self {
        let mut found = Self {
            single: 0,
            joined: 0,
            toned: 0,
            paired: 0,
            countries: false,
            regions: false,
        };
        let (mut singles, mut joins, mut tones, mut pairs) = (0_u32, 0_u32, 0_u32, 0_u32);
        let mut ask = |since: Since, asked: &mut u32, known: &mut u32, text: String| {
            let bit = 1 << since;
            if since > 0 && *asked & bit == 0 {
                *asked |= bit;
                if draws(&text) {
                    *known |= bit;
                }
            }
        };
        for emoji in all() {
            let own = emoji.text.to_owned();
            if is_joined(emoji) {
                ask(emoji.since, &mut joins, &mut found.joined, own);
            } else {
                ask(emoji.since, &mut singles, &mut found.single, own);
            }
            let (one, two) = match emoji.tones {
                Tones::None => (0, 0),
                Tones::One { since, pair } => (since, pair.map_or(0, |(_, since)| since)),
                Tones::Two { since } => (0, since),
            };
            // A tone says nothing if the emoji itself is as new.
            if one > emoji.since {
                let text = emoji.with(Some(Tone::Medium));
                ask(one, &mut tones, &mut found.toned, text);
            }
            if let Some(text) = emoji.with_two(Tone::Light, Tone::Dark) {
                ask(two, &mut pairs, &mut found.paired, text);
            }
        }
        // Windows has no flags of countries, and only some have those of regions.
        found.countries = draws("🇯🇵");
        found.regions = draws("🏴󠁧󠁢󠁳󠁣󠁴󠁿");
        found
    }

    pub fn draws(&self, emoji: &Emoji) -> bool {
        if emoji.group == Group::Flags && !is_joined(emoji) {
            if emoji.region().is_some() {
                return self.countries;
            }
            if emoji.text.contains('\u{e007f}') {
                return self.regions;
            }
        }
        let bits = if is_joined(emoji) {
            self.joined
        } else {
            self.single
        };
        has(bits, emoji.since)
    }

    /// Whether one skin tone for all of it can be drawn.
    pub fn draws_tones(&self, emoji: &Emoji) -> bool {
        match emoji.tones {
            Tones::None => false,
            Tones::One { since, .. } => since <= emoji.since || has(self.toned, since),
            Tones::Two { since } => has(self.paired, since),
        }
    }

    /// Whether two people can have different ones.
    pub fn draws_two(&self, emoji: &Emoji) -> bool {
        match emoji.tones {
            Tones::Two { since }
            | Tones::One {
                pair: Some((_, since)),
                ..
            } => has(self.paired, since),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find;

    fn one(text: &str) -> &'static Emoji {
        find(text).unwrap().emoji
    }

    #[test]
    fn an_old_device_offers_what_it_can_draw() {
        // One that stopped at 14.0, without flags of countries, as an old Windows.
        let mut asked = vec![];
        let support = Support::probe(|text| {
            asked.push(text.to_owned());
            let found = find(text).unwrap();
            let newest = match (found.tones.len(), found.emoji.tones) {
                (1, Tones::One { since, .. }) => since,
                (2, Tones::Two { since }) => since,
                (2, Tones::One { pair, .. }) => pair.unwrap().1,
                _ => found.emoji.since,
            };
            newest <= 6 && found.emoji.region().is_none()
        });
        assert!((20..50).contains(&asked.len()), "{}", asked.len());
        for (text, drawn) in [
            ("😀", true),
            ("🫠", true),
            ("👩‍💻", true),
            ("🫨", false),
            ("🫫", false),
            ("🐦‍🔥", false),
            ("🇯🇵", false),
            ("🏴‍☠️", true),
            ("🏁", true),
            ("🏴󠁧󠁢󠁳󠁣󠁴󠁿", true),
        ] {
            assert_eq!(support.draws(one(text)), drawn, "{text}");
        }
        assert!(support.draws_tones(one("👍")) && support.draws_two(one("🤝")));
        // Bunny ears had no tones before 17.0.
        assert!(support.draws(one("👯")) && !support.draws_tones(one("👯")));
        assert!(!support.draws_two(one("👯")) && !support.draws_two(one("👍")));
        let none = Support::probe(|_| false);
        assert!(none.draws(one("😀")) && !none.draws(one("🏴‍☠️")));
        let every = Support::default();
        assert!(all().iter().all(|emoji| every.draws(emoji)));
        assert!(Support::probe(|_| true).draws(one("🫫")));
    }
}
