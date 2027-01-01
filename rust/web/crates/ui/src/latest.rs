//! Answers and results that come after something newer.
use leptos::prelude::*;

/// Which question about something was the last one. Answers can come in another order than their
/// questions, and then an older one says nothing any more.
#[derive(Clone, Copy)]
pub struct Latest(StoredValue<u32>);

impl Default for Latest {
    fn default() -> Self {
        Self(StoredValue::new(0))
    }
}

impl Latest {
    /// Something is asked now, or nobody waits for an answer any more. The number belongs to this
    /// question.
    pub fn begin(self) -> u32 {
        let next = self.0.try_update_value(|last| {
            *last = last.wrapping_add(1);
            *last
        });
        next.unwrap_or_default()
    }

    /// False, too, if the page is gone.
    pub fn is_last(self, asked: u32) -> bool {
        self.0.try_get_value() == Some(asked)
    }
}

/// What a form says about its last click: that it worked, or why it didn't, and never both.
#[derive(Clone, Copy)]
pub struct Outcome {
    clicks: Latest,
    pub done: RwSignal<Option<String>>,
    pub problem: RwSignal<Option<String>>,
}

impl Default for Outcome {
    fn default() -> Self {
        Self {
            clicks: Latest::default(),
            done: RwSignal::new(None),
            problem: RwSignal::new(None),
        }
    }
}

impl Outcome {
    /// For the click. The number belongs to what comes of it.
    pub fn begin(self) -> u32 {
        self.done.try_set(None);
        self.clicks.begin()
    }

    /// Says nothing after a later click. Somebody wants to know what comes of that one.
    pub fn succeeded(self, click: u32, words: impl Into<String>) {
        if self.clicks.is_last(click) {
            self.problem.try_set(None);
            self.done.try_set(Some(words.into()));
        }
    }

    /// Always says so, because nothing else tells that an earlier one didn't work.
    pub fn failed(self, why: impl Into<String>) {
        self.done.try_set(None);
        self.problem.try_set(Some(why.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_question_has_an_answer() {
        Owner::new().with(|| {
            let latest = Latest::default();
            let (first, second) = (latest.begin(), latest.begin());
            assert!(!latest.is_last(first));
            assert!(latest.is_last(second));
            // A dialog was closed, and nobody asked again.
            latest.begin();
            assert!(!latest.is_last(second));
        });
    }

    #[test]
    fn a_form_never_says_that_it_worked_and_that_it_did_not() {
        Owner::new().with(|| {
            let outcome = Outcome::default();
            let now = || {
                (
                    outcome.done.get_untracked(),
                    outcome.problem.get_untracked(),
                )
            };
            let words = |text: &str| Some(text.to_owned());
            // The first is saved after the second click, and then the second is refused.
            let (first, second) = (outcome.begin(), outcome.begin());
            outcome.succeeded(first, "Saved.");
            assert_eq!(now(), (None, None));
            outcome.failed("The port is a number.");
            assert_eq!(now(), (None, words("The port is a number.")));
            // The other way round nobody may miss the refusal.
            outcome.succeeded(second, "Saved.");
            assert_eq!(now(), (words("Saved."), None));
            outcome.failed("Not today.");
            assert_eq!(now(), (None, words("Not today.")));
            outcome.succeeded(outcome.begin(), "Saved.");
            assert_eq!(now(), (words("Saved."), None));
        });
    }
}
