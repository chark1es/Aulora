//! The names to choose from while someone writes `@` or `#`.
use aulora_client_chat::{
    Names,
    mentions::{Token, complete, suggest, token},
};
use std::ops::Range;

/// How many are shown at most.
const MOST: usize = 8;

/// A name, and what it stands for.
pub(super) type Choice = (String, &'static str);

/// What someone is naming right now, and what it can be.
pub(super) struct Naming {
    token: Token,
    pub found: Vec<Choice>,
    pub chosen: usize,
    closed: bool,
}

/// What can stand after this mark.
fn choices(names: &Names, mark: char) -> Vec<Choice> {
    if mark == '#' {
        let channels = names.channels.iter();
        return channels
            .map(|(_, name)| (name.clone(), "channel"))
            .collect();
    }
    let people = names.people.iter();
    let mut all: Vec<Choice> = people.map(|(_, name)| (name.clone(), "person")).collect();
    if names.everyone {
        all.push(("everyone".into(), "all who can read this"));
    }
    if names.here {
        all.push(("here".into(), "all who are online"));
    }
    all
}

impl Naming {
    /// The name that isn't finished in front of the caret. `before` stays as it is if it is
    /// still the same one.
    pub fn at(text: &str, caret: Option<usize>, before: Option<Self>) -> Option<Self> {
        let token = token(text, caret?)?;
        let same = before.filter(|before| before.token == token);
        Some(same.unwrap_or(Self {
            token,
            found: vec![],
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

    /// Finds the names that fit. More of them can become known meanwhile, and what is chosen
    /// stays chosen then.
    pub fn look(&mut self, names: &Names) {
        let before = self.found.get(self.chosen).cloned();
        let all = choices(names, self.token.mark);
        let fitting = all.iter().map(|(name, _)| name.as_str());
        let best = suggest(&self.token.query, fitting, MOST);
        self.found = best.into_iter().map(|at| all[at].clone()).collect();
        let still = before.and_then(|before| self.found.iter().position(|one| *one == before));
        self.chosen = still.unwrap_or(0);
    }

    /// Goes to the next one or the one before, and around at the ends.
    pub fn step(&mut self, down: bool) {
        let count = self.found.len().max(1);
        self.chosen = (self.chosen + if down { 1 } else { count - 1 }) % count;
    }

    /// Which part of the text a name replaces, and with what. The caret goes behind it.
    pub fn fill(&self, text: &str, at: usize) -> Option<(Range<usize>, String)> {
        let (name, _) = self.found.get(at)?;
        let Token { mark, start, query } = &self.token;
        let end = start + mark.len_utf8() + query.len();
        // The text can have changed since.
        if token(text, end).as_ref() != Some(&self.token) {
            return None;
        }
        let (done, caret) = complete(text, end, &self.token, name);
        // A space that is there already is the one behind the name.
        let space = usize::from(text[end..].starts_with(' '));
        Some((*start..end + space, done[*start..caret].to_owned()))
    }

    /// The choice, for screen readers.
    pub fn spoken(&self) -> String {
        let choice = self.found.get(self.chosen).filter(|_| self.is_open());
        choice.map_or(String::new(), |(name, about)| {
            let (at, count) = (self.chosen + 1, self.found.len());
            format!("{name}, {about}, {at} of {count}")
        })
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
    fn a_mark_offers_what_can_stand_behind_it() {
        let names = names(&["Theo Park", "Thea Holm", "Mira"]);
        let found = |text: &str| -> Vec<String> {
            let found = open(text, &names).found.into_iter();
            found.map(|(name, _)| name).collect()
        };
        assert_eq!(found("hi @th"), ["Thea Holm", "Theo Park"]);
        assert_eq!(found("@every"), ["everyone"]);
        assert_eq!(found("see #th"), ["theory"]);
        assert!(Naming::at("hi", Some(2), None).is_none());
        // Text is selected, or an input method is at work.
        assert!(Naming::at("@th", None, None).is_none());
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
