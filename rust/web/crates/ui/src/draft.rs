//! What stands in a field where the server has something too, and what of it may be saved. There
//! are no signals here, so a test can try every order of what happens. [`Text`](crate::Text)
//! puts it on a page.

/// Everything about such a field except what is typed in it, which each of these is told.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Draft {
    /// What stands there until the server has said something.
    start: String,
    /// What the server had when they began. Nothing until it has said that, and until they have
    /// chosen, if it came after they typed and has to be read.
    base: Option<String>,
    /// What somebody else made of it, until they choose.
    theirs: Option<String>,
    /// What they wanted to save, in order, until the server has it.
    sent: Vec<String>,
    /// Whether the text is worth reading before it is replaced.
    is_long: bool,
    /// Grows when somebody else has changed it.
    others: u32,
    /// How often the server was asked, and the last question whose answer still says something.
    asked: u32,
    outdated: u32,
}

/// A text as it was when somebody pressed Save: see [`Text::take`](crate::Text::take).
#[derive(Clone, Debug)]
pub struct Taken {
    pub text: String,
    others: u32,
    is_untouched: bool,
}

impl Taken {
    /// The field was still waiting for the server, and nobody had typed into it. So they can't
    /// have wanted to save what was in there.
    pub fn is_untouched(&self) -> bool {
        self.is_untouched
    }
}

/// The server takes the blanks around a text away, so they are no difference.
fn same(one: &str, other: &str) -> bool {
    one.trim() == other.trim()
}

impl Draft {
    pub fn new(start: String, is_long: bool) -> Self {
        Self {
            start,
            is_long,
            ..Self::default()
        }
    }

    pub fn theirs(&self) -> Option<&String> {
        self.theirs.as_ref()
    }

    /// What the server had when they changed it.
    pub fn seen(&self) -> &str {
        self.base.as_ref().unwrap_or(&self.start)
    }

    pub fn is_changed(&self, typed: &str) -> bool {
        !same(typed, self.seen())
    }

    /// The server hasn't said anything, and neither have they. Whoever has pressed Save and then
    /// emptied the field has.
    fn is_untouched(&self, typed: &str) -> bool {
        let is_new = self.base.is_none() && self.theirs.is_none() && self.sent.is_empty();
        is_new && same(typed, &self.start)
    }

    /// The server is asked now. The number belongs to its answer.
    pub fn ask(&mut self) -> u32 {
        self.asked += 1;
        self.asked
    }

    /// Whether the answer to this question still says something. It doesn't after the one to a
    /// later question, or if a text was saved since.
    pub fn is_news(&mut self, asked: u32) -> bool {
        let is_news = asked > self.outdated;
        self.outdated = self.outdated.max(asked);
        is_news
    }

    /// The server has this now. Returns what takes the place of what is typed.
    pub fn hear(&mut self, now: String, typed: &str) -> Option<String> {
        let Some(base) = &self.base else {
            return self.hear_first(now, typed);
        };
        let is_own = self.sent.iter().any(|sent| same(sent, &now));
        let is_other = !is_own && !same(base, &now);
        if is_other {
            self.others += 1;
        }
        if is_own && typed != now {
            // They saved this and have gone on, perhaps back to what was there before.
            self.base = Some(now);
            self.theirs = None;
            None
        } else if typed == base || typed == now {
            if is_other {
                self.sent.clear();
            }
            self.theirs = None;
            self.base = Some(now.clone());
            Some(now)
        } else {
            // If it is what they began from, then nobody has changed it after all.
            self.theirs = (*base != now).then_some(now);
            None
        }
    }

    fn hear_first(&mut self, now: String, typed: &str) -> Option<String> {
        if self.is_untouched(typed) {
            self.base = Some(now.clone());
            return Some(now);
        }
        // What they wanted to save counts, whatever has become of the field since.
        let mine = self.sent.last().map_or(typed, String::as_str);
        if self.is_long && !now.trim().is_empty() && !same(mine, &now) {
            self.theirs = Some(now);
        } else {
            // Whoever is quicker than the answer hasn't lost to anybody.
            self.base = Some(now);
            self.theirs = None;
        }
        None
    }

    pub fn take(&mut self, typed: &str) -> Taken {
        let is_untouched = self.is_untouched(typed);
        if !is_untouched {
            self.sent.push(typed.to_owned());
        }
        Taken {
            text: typed.to_owned(),
            others: self.others,
            is_untouched,
        }
    }

    /// What of it may be saved: nothing while somebody has to choose, or if somebody else has
    /// changed it since. If nobody had typed anything, it is what the server has.
    pub fn ready(&mut self, taken: &Taken) -> Option<String> {
        if taken.is_untouched {
            return self.theirs.is_none().then(|| self.seen().to_owned());
        }
        let is_theirs = taken.others != self.others && !same(&taken.text, self.seen());
        let waits = is_theirs || self.theirs.is_some();
        let is_there = self.sent.contains(&taken.text);
        if waits {
            self.sent.retain(|sent| *sent != taken.text);
        } else if !is_there {
            self.sent.push(taken.text.clone());
        }
        (!waits).then(|| taken.text.clone())
    }

    /// The server took this. The page can have heard of it before the answer, and then it isn't
    /// somebody else's.
    pub fn saved(&mut self, text: String) {
        if self.theirs.as_ref().is_some_and(|one| same(one, &text)) {
            self.theirs = None;
        }
        // They can have saved another one since.
        if let Some(at) = self.sent.iter().position(|sent| same(sent, &text)) {
            self.sent.drain(..=at);
        }
        self.base = Some(text);
        self.outdated = self.asked;
    }

    /// It is about something else now.
    pub fn reset(&mut self, now: String) {
        self.base = Some(now);
        self.theirs = None;
        self.sent.clear();
        self.outdated = self.asked;
    }

    /// They have read the other text, and theirs stays. The next save replaces it.
    pub fn keep_mine(&mut self) {
        if let Some(theirs) = self.theirs.take() {
            self.base = Some(theirs);
        }
    }

    /// Returns what takes the place of what is typed.
    pub fn take_theirs(&mut self) -> Option<String> {
        let theirs = self.theirs.take()?;
        self.others += 1;
        self.sent.clear();
        self.base = Some(theirs.clone());
        Some(theirs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field and what is typed in it.
    struct Field(Draft, String);

    impl Field {
        fn new(is_long: bool) -> Self {
            Self(Draft::new(String::new(), is_long), String::new())
        }

        fn put(&mut self, new: Option<String>) {
            if let Some(new) = new {
                self.1 = new;
            }
        }

        fn hear(&mut self, now: &str) {
            let new = self.0.hear(now.into(), &self.1);
            self.put(new);
        }

        fn answer(&mut self, asked: u32, now: &str) {
            if self.0.is_news(asked) {
                self.hear(now);
            }
        }

        fn take(&mut self) -> Taken {
            self.0.take(&self.1)
        }

        /// What is typed, what the server had, and what somebody else made of it.
        fn now(&self) -> (&str, &str, Option<&str>) {
            let theirs = self.0.theirs().map(String::as_str);
            (&self.1, self.0.seen(), theirs)
        }
    }

    /// Someone types a text, saves it and empties the field again. The first answer still has the
    /// old text, because the question was sent before all of that. It can come at any moment.
    #[test]
    fn a_first_answer_that_comes_late_undoes_nothing() {
        const STEPS: usize = 4;
        // The server can take the text before the field is emptied, or after it.
        for is_quick in [true, false] {
            for empties in [true, false] {
                for comes in 0..=STEPS {
                    let mut field = Field::new(false);
                    let asked = field.0.ask();
                    for step in 0..=STEPS {
                        if step == comes {
                            field.answer(asked, "old");
                        }
                        match step {
                            0 => field.1 = "new".into(),
                            1 => {
                                let taken = field.take();
                                assert_eq!(field.0.ready(&taken).as_deref(), Some("new"));
                            }
                            2 | 3 if (step == 2) == is_quick => field.0.saved("new".into()),
                            2 | 3 if empties => field.1.clear(),
                            _ => {}
                        }
                    }
                    let typed = if empties { "" } else { "new" };
                    let case = (is_quick, empties, comes);
                    assert_eq!(field.now(), (typed, "new", None), "{case:?}");
                }
            }
        }
    }

    /// The same for a long text, whose form asks once more with the click and saves only then.
    #[test]
    fn a_long_text_that_nobody_has_read_is_never_replaced() {
        for empties in [true, false] {
            for (is_first, saved) in [(true, "old"), (false, "old"), (true, ""), (true, "new")] {
                let mut field = Field::new(true);
                let first = field.0.ask();
                field.1 = "new".into();
                let taken = field.take();
                let second = field.0.ask();
                if empties {
                    field.1.clear();
                }
                if is_first {
                    field.answer(first, saved);
                }
                field.answer(second, saved);
                field.answer(first, saved);
                let typed = if empties { "" } else { "new" };
                let ready = field.0.ready(&taken);
                if saved == "old" {
                    // Both stand there, and nothing has left.
                    assert_eq!(ready, None);
                    assert_eq!(field.now(), (typed, "", Some("old")));
                    // Hearing it again is no choice, and neither is another click.
                    field.hear("old");
                    let again = field.take();
                    assert_eq!(field.0.ready(&again), None);
                    field.0.keep_mine();
                    let again = field.take();
                    assert_eq!(field.0.ready(&again).as_deref(), Some(typed));
                } else {
                    assert_eq!(ready.as_deref(), Some("new"));
                    assert_eq!(field.now(), (typed, saved, None));
                }
            }
        }
    }

    #[test]
    fn whoever_has_only_emptied_the_field_again_gets_the_text_that_is_saved() {
        for is_long in [true, false] {
            let mut field = Field::new(is_long);
            field.1 = "new".into();
            field.1.clear();
            assert!(field.take().is_untouched());
            field.hear("old");
            assert_eq!(field.now(), ("old", "old", None));
        }
    }

    #[test]
    fn an_older_answer_says_nothing_after_a_newer_one() {
        let mut field = Field::new(true);
        let (first, second) = (field.0.ask(), field.0.ask());
        field.answer(second, "newer");
        field.answer(first, "older");
        assert_eq!(field.now(), ("newer", "newer", None));
    }

    #[test]
    fn two_saves_in_a_row_are_both_their_own() {
        // The second click comes before the answer to the first.
        let mut field = Field::new(false);
        field.hear("old");
        field.1 = "one".into();
        let one = field.take();
        assert_eq!(field.0.ready(&one).as_deref(), Some("one"));
        field.1 = "two".into();
        let two = field.take();
        field.hear("one");
        assert_eq!(field.0.ready(&two).as_deref(), Some("two"));
        field.0.saved("one".into());
        field.1 = "three".into();
        field.hear("two");
        field.0.saved("two".into());
        assert_eq!(field.now(), ("three", "two", None));
    }

    #[test]
    fn a_change_that_was_none_needs_no_choice() {
        let mut field = Field::new(false);
        field.hear("old");
        field.1 = "mine".into();
        field.hear("theirs");
        assert_eq!(field.now(), ("mine", "old", Some("theirs")));
        field.hear("old");
        assert_eq!(field.now(), ("mine", "old", None));
    }

    #[test]
    fn a_text_that_somebody_else_has_written_is_not_replaced_by_an_older_click() {
        // By then the same words stand in the field.
        for typed in ["old", "theirs"] {
            let mut field = Field::new(false);
            field.hear("old");
            field.1 = "mine".into();
            let taken = field.take();
            field.1 = typed.into();
            field.hear("theirs");
            assert_eq!(field.0.ready(&taken), None);
            assert_eq!(field.now(), ("theirs", "theirs", None));
        }
        // Nor if they have chosen the other one since.
        let mut field = Field::new(false);
        field.hear("old");
        field.1 = "mine".into();
        let taken = field.take();
        field.hear("theirs");
        let new = field.0.take_theirs();
        field.put(new);
        assert_eq!(field.0.ready(&taken), None);
        assert_eq!(field.now(), ("theirs", "theirs", None));
    }
}
