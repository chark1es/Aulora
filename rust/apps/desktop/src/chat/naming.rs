//! What to choose from while someone writes: names behind `@` or `#`, and emojis behind `:`.
use aulora_client_chat::{
    Names,
    mentions::{Offer, Token, complete, offers, token},
};
use aulora_client_emoji::{Support, Tone};
use aulora_conversation::codes;
use std::ops::Range;

/// How many emojis are offered for a code.
const CODES: usize = 8;

#[derive(Clone, PartialEq)]
enum What {
    Name(Token),
    Code(codes::Token),
}

/// What someone is naming right now, and what it can be.
pub(super) struct Naming {
    what: What,
    pub found: Vec<Offer>,
    /// For a code, the emoji of each.
    signs: Vec<String>,
    pub chosen: usize,
    closed: bool,
}

impl Naming {
    /// The name that isn't finished in front of the caret. `before` stays as it is if it is
    /// still the same one.
    pub fn at(text: &str, caret: Option<usize>, before: Option<Self>) -> Option<Self> {
        let caret = caret?;
        let name = token(text, caret).map(|it| (it.start, What::Name(it)));
        let code = codes::token(text, caret).map(|it| (it.start, What::Code(it)));
        // Names can have several words, so a code can stand in one. It was begun later.
        let both = name.into_iter().chain(code);
        let (_, what) = both.max_by_key(|(start, _)| *start)?;
        let same = before.filter(|before| before.what == what);
        Some(same.unwrap_or(Self {
            what,
            found: vec![],
            signs: vec![],
            chosen: 0,
            closed: false,
        }))
    }

    /// Whoever wrote this doesn't want to choose, until they write on.
    pub fn close(&mut self) {
        self.closed = true;
    }

    pub fn is_open(&self) -> bool {
        !self.closed && !self.found.is_empty()
    }

    /// Whether it is an emoji and not a name.
    pub fn is_code(&self) -> bool {
        matches!(self.what, What::Code(_))
    }

    /// Finds the emojis that fit. Nothing changes for a name.
    pub fn look_for_codes(&mut self, support: &Support, tone: Option<Tone>) {
        let What::Code(token) = &self.what else {
            return;
        };
        let all = codes::offers(token, support, tone, CODES);
        self.signs = all.iter().map(|one| one.sign.clone()).collect();
        let offers = all.into_iter().map(|one| Offer {
            name: format!("{} :{}:", one.sign, one.code),
            kind: one.name,
        });
        self.found = offers.collect();
        self.chosen = self.chosen.min(self.found.len().saturating_sub(1));
    }

    /// The emoji and its name, once someone takes this one.
    pub fn emoji(&self, at: usize) -> Option<(String, String)> {
        Some((
            self.signs.get(at)?.clone(),
            self.found.get(at)?.kind.clone(),
        ))
    }

    /// Finds the names that fit. More of them can become known meanwhile, and what is chosen
    /// stays chosen then. Nothing changes for an emoji.
    pub fn look(&mut self, names: &Names) {
        let What::Name(token) = &self.what else {
            return;
        };
        let before = self.found.get(self.chosen).cloned();
        self.found = offers(names, token);
        let still = before.and_then(|before| self.found.iter().position(|one| *one == before));
        self.chosen = still.unwrap_or(0);
    }

    /// Goes to the next one or the one before, and around at the ends.
    pub fn step(&mut self, down: bool) {
        let count = self.found.len().max(1);
        self.chosen = (self.chosen + if down { 1 } else { count - 1 }) % count;
    }

    /// Which part of the text the choice replaces, and with what. The caret goes behind it.
    pub fn fill(&self, text: &str, at: usize) -> Option<(Range<usize>, String)> {
        let own = match &self.what {
            What::Name(own) => own,
            What::Code(own) => {
                let end = own.start + 1 + own.query.len();
                let still = codes::token(text, end).as_ref() == Some(own);
                return still.then_some((own.start..end, self.signs.get(at)?.clone()));
            }
        };
        let name = &self.found.get(at)?.name;
        let Token { mark, start, query } = own;
        let end = start + mark.len_utf8() + query.len();
        // The text can have changed since.
        if token(text, end).as_ref() != Some(own) {
            return None;
        }
        let (done, caret) = complete(text, end, own, name);
        // A space that is there already is the one behind the name.
        let space = usize::from(text[end..].starts_with(' '));
        Some((*start..end + space, done[*start..caret].to_owned()))
    }

    /// The choice, for screen readers.
    pub fn spoken(&self) -> String {
        let choice = self.found.get(self.chosen).filter(|_| self.is_open());
        let spoken = choice.map(|Offer { name, kind }| {
            let (at, count) = (self.chosen + 1, self.found.len());
            format!("{name}, {kind}, {at} of {count}")
        });
        spoken.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Id;

    fn names(people: &[&str]) -> Names {
        let list = |names: &[&str]| {
            let each = names.iter().enumerate();
            each.map(|(at, name)| (Id::new(format!("n{at}")).unwrap(), (*name).to_owned()))
                .collect()
        };
        Names {
            people: list(people),
            channels: list(&["general", "theory"]),
            everyone: true,
            here: true,
            ..Names::default()
        }
    }

    fn open(text: &str, names: &Names) -> Naming {
        let mut naming = Naming::at(text, Some(text.len()), None).unwrap();
        naming.look(names);
        naming
    }

    #[test]
    fn names_are_offered_only_where_the_caret_is_behind_a_mark() {
        let names = names(&["Theo Park", "Thea Holm", "Mira"]);
        assert_eq!(open("hi @th", &names).spoken(), "Thea Holm, person, 1 of 2");
        assert_eq!(open("see #th", &names).spoken(), "theory, channel, 1 of 1");
        assert!(Naming::at("hi", Some(2), None).is_none());
        // Text is selected, or an input method is at work.
        assert!(Naming::at("@th", None, None).is_none());
    }

    #[test]
    fn a_code_offers_emojis_and_becomes_one() {
        let text = "@mira :tad";
        let mut naming = Naming::at(text, Some(text.len()), None).unwrap();
        assert!(naming.is_code(), "it was begun later than the name");
        naming.look_for_codes(&Support::default(), None);
        assert_eq!(naming.found[0].name, "🎉 :tada:");
        assert!(
            naming
                .spoken()
                .starts_with("🎉 :tada:, party popper, 1 of ")
        );
        assert_eq!(naming.fill(text, 0), Some((6..10, "🎉".into())));
        assert_eq!(naming.fill("@mira", 0), None);
        assert!(Naming::at("at 10:30", Some(8), None).is_none());
    }

    #[test]
    fn the_choice_stays_when_more_names_arrive() {
        let mut naming = open("@th", &names(&["Theo Park", "Theodora"]));
        naming.step(false);
        assert_eq!(naming.spoken(), "Theodora, person, 2 of 2");
        naming.look(&names(&["Theo Park", "Theodora", "Thea Holm"]));
        assert_eq!(naming.spoken(), "Theodora, person, 3 of 3");
        naming.step(true);
        assert_eq!(naming.spoken(), "Thea Holm, person, 1 of 3");
    }

    #[test]
    fn a_closed_list_opens_again_with_the_next_letter() {
        let names = names(&["Theo Park"]);
        let mut naming = open("@t", &names);
        naming.close();
        let mut same = Naming::at("@t", Some(2), Some(naming)).unwrap();
        same.look(&names);
        assert!(!same.is_open() && same.spoken().is_empty());
        let mut next = Naming::at("@th", Some(3), Some(same)).unwrap();
        next.look(&names);
        assert!(next.is_open());
    }

    #[test]
    fn a_name_replaces_only_what_was_written_of_it() {
        let names = names(&["Theo Park"]);
        for (text, caret, done) in [
            ("hi @th", 6, "hi @Theo Park "),
            ("hi @th, all", 6, "hi @Theo Park , all"),
            ("hi @th all", 6, "hi @Theo Park all"),
        ] {
            let mut naming = Naming::at(text, Some(caret), None).unwrap();
            naming.look(&names);
            let (range, name) = naming.fill(text, 0).unwrap();
            let mut whole = text.to_owned();
            whole.replace_range(range, &name);
            assert_eq!(whole, done);
            assert!(naming.fill(text, 1).is_none());
            assert!(naming.fill("something else", 0).is_none());
        }
    }
}
