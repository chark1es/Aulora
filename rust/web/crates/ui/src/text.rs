//! What someone types where the server has something too.
use crate::{
    Show, TextField,
    draft::{Draft, Taken},
};
use leptos::prelude::*;
use std::collections::BTreeSet;

/// A text that follows the server until someone types into it. What was typed before the
/// server's first answer stays. If somebody else changes it later, both stand there, and
/// the person chooses. The rules are in [`Draft`].
#[derive(Clone, Copy)]
pub struct Text {
    pub value: RwSignal<String>,
    draft: RwSignal<Draft>,
}

impl Text {
    /// `now` is there until the server's answer comes.
    pub fn new(now: impl Into<String>) -> Self {
        Self::with(now.into(), false)
    }

    /// The same for a text that is worth reading before it is replaced. If they were quicker than
    /// the server's first answer, both stand there, and they choose.
    pub fn long() -> Self {
        Self::with(String::new(), true)
    }

    fn with(now: String, is_long: bool) -> Self {
        Self {
            value: RwSignal::new(now.clone()),
            draft: RwSignal::new(Draft::new(now, is_long)),
        }
    }

    /// Changes what is known, and then what stands in the field. Nothing if the page is gone.
    fn change_with<T>(
        self,
        act: impl FnOnce(&mut Draft, &str) -> (Option<String>, T),
    ) -> Option<T> {
        let typed = self.value.try_get_untracked()?;
        let mut draft = self.draft.try_get_untracked()?;
        let (new, found) = act(&mut draft, &typed);
        self.draft.set(draft);
        if let Some(new) = new {
            self.value.set(new);
        }
        Some(found)
    }

    /// The server has this now.
    pub fn follow(self, now: String) {
        self.change_with(|draft, typed| (draft.hear(now, typed), ()));
    }

    /// Call it before a question whose answer has the text. An answer can come after a save, and
    /// say what was there before.
    pub fn ask(self) -> u32 {
        let asked = self.change_with(|draft, _| (None, draft.ask()));
        asked.unwrap_or_default()
    }

    /// The answer to that question. False if it says nothing any more, or if the page is gone.
    pub fn answer(self, asked: u32, now: String) -> bool {
        let is_news = self.change_with(|draft, typed| {
            let is_news = draft.is_news(asked);
            let new = is_news.then(|| draft.hear(now, typed));
            (new.flatten(), is_news)
        });
        is_news == Some(true)
    }

    pub fn is_changed(self) -> bool {
        self.value
            .with(|value| self.draft.with(|draft| draft.is_changed(value)))
    }

    /// What to send, or nothing if they didn't change it: somebody else can have done that a
    /// moment ago. Ask [`Text::ready`] before.
    pub fn change(self) -> Option<String> {
        untrack(|| self.is_changed()).then(|| self.value.get_untracked())
    }

    /// What to save, or nothing while somebody else's text waits for a choice.
    pub fn ready(self) -> Option<String> {
        self.ready_as(&self.take())
    }

    /// Call it with the click, for a form that asks the server something before it saves. What
    /// is typed from then on isn't what they wanted to save.
    pub fn take(self) -> Taken {
        let typed = self.value.get_untracked();
        let mut draft = self.draft.get_untracked();
        let taken = draft.take(&typed);
        self.draft.set(draft);
        taken
    }

    /// The same as [`Text::ready`] for what was taken before. Nothing, too, if somebody else has
    /// changed it since, also if this person has gone back to the old text meanwhile. If nobody had
    /// typed anything, it is what the server has.
    pub fn ready_as(self, taken: &Taken) -> Option<String> {
        self.change_with(|draft, _| (None, draft.ready(taken)))
            .flatten()
    }

    /// What the server had when they changed it, for a server that compares that.
    pub fn seen(self) -> String {
        self.draft.with_untracked(|draft| draft.seen().to_owned())
    }

    /// The same two together, for a command with a field for each. Both are nothing without a
    /// change.
    pub fn sends(self) -> (Option<String>, Option<String>) {
        let change = self.change();
        let seen = change.is_some().then(|| self.seen());
        (change, seen)
    }

    /// The server took this.
    pub fn saved(self, text: String) {
        self.draft.try_update(|draft| draft.saved(text));
    }

    /// It is about something else now.
    pub fn reset(self, now: String) {
        self.change_with(|draft, _| {
            draft.reset(now.clone());
            (Some(now), ())
        });
    }

    /// Said below a field, with the choice.
    pub fn meanwhile(self) -> AnyView {
        let theirs = move || self.draft.with(|draft| draft.theirs().cloned());
        view! {
            <Show when=move || theirs().is_some()>
                <div class="stack">
                    <p class="problem" role="alert">
                        "Somebody else has changed this meanwhile."
                    </p>
                    <pre class="code">{theirs}</pre>
                    <div class="actions">
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| self.draft.update(Draft::keep_mine)
                        >
                            "Keep mine"
                        </button>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                self.change_with(|draft, _| (draft.take_theirs(), ()));
                            }
                        >
                            "Take theirs"
                        </button>
                    </div>
                </div>
            </Show>
        }
        .into_any()
    }

    pub fn field(self, label: impl Into<String>, hint: &'static str) -> AnyView {
        let label = label.into();
        view! {
            <TextField label value=self.value required=false hint />
            {self.meanwhile()}
        }
        .into_any()
    }
}

/// The same for what is on or off. Two people who change it can only want the same, so nobody
/// ever has to choose.
#[derive(Clone, Copy)]
pub struct Flag {
    pub on: RwSignal<bool>,
    base: RwSignal<bool>,
}

impl Flag {
    pub fn new(now: bool) -> Self {
        Self {
            on: RwSignal::new(now),
            base: RwSignal::new(now),
        }
    }

    /// The server has this now.
    pub fn follow(self, now: bool) {
        if self.change().is_none() {
            self.on.set(now);
        }
        self.base.set(now);
    }

    pub fn is_changed(self) -> bool {
        self.on.get() != self.base.get()
    }

    /// What to send, or nothing if they didn't change it.
    pub fn change(self) -> Option<bool> {
        let on = self.on.get_untracked();
        (on != self.base.get_untracked()).then_some(on)
    }
}

/// A list as it is `now`, with what this person has added and taken out since they saw it.
/// Whatever others did to it meanwhile stays.
pub fn merged<T: Ord + Clone>(
    now: &BTreeSet<T>,
    seen: &BTreeSet<T>,
    mine: &BTreeSet<T>,
) -> BTreeSet<T> {
    let stays = now
        .iter()
        .filter(|one| mine.contains(*one) || !seen.contains(*one));
    stays.chain(mine.difference(seen)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_keeps_what_others_did_to_it() {
        let set = |names: &str| -> BTreeSet<String> {
            names.split_whitespace().map(str::to_owned).collect()
        };
        let after = |now: &str, seen: &str, mine: &str| merged(&set(now), &set(seen), &set(mine));
        // One takes Alice out, and the other adds Bob.
        assert_eq!(
            after("mira", "alice mira", "alice bob mira"),
            set("bob mira")
        );
        // One adds Carol, and the other takes Alice out.
        assert_eq!(after("alice carol", "alice", ""), set("carol"));
        // Both do the same, or nobody does anything.
        assert_eq!(after("bob", "alice", "bob"), set("bob"));
        assert_eq!(after("alice", "alice", "alice"), set("alice"));
    }

    /// What `test` does with a text that follows the server, which has "old".
    fn with(test: impl FnOnce(Text)) {
        Owner::new().with(|| {
            let text = Text::new("");
            text.follow("old".into());
            test(text);
        });
    }

    fn now(text: Text) -> (String, bool, Option<String>) {
        let theirs = text.draft.with_untracked(|draft| draft.theirs().cloned());
        (text.value.get_untracked(), text.is_changed(), theirs)
    }

    #[test]
    fn going_back_to_the_old_text_while_it_is_saved_is_a_change_too() {
        // The page can hear of it before the answer comes, and after it.
        for early in [true, false] {
            with(|text| {
                text.value.set("new".into());
                assert_eq!(text.ready().as_deref(), Some("new"));
                text.value.set("old".into());
                if early {
                    text.follow("new".into());
                }
                text.saved("new".into());
                if !early {
                    text.follow("new".into());
                }
                assert_eq!(now(text), ("old".into(), true, None));
            });
        }
    }

    #[test]
    fn what_is_typed_after_the_click_is_not_saved_with_it() {
        with(|text| {
            text.value.set("new".into());
            let taken = text.take();
            text.value.set("new and unfin".into());
            text.follow("old".into());
            assert_eq!(text.ready_as(&taken).as_deref(), Some("new"));
            text.saved("new".into());
            assert_eq!(now(text), ("new and unfin".into(), true, None));
        });
        // Somebody else was quicker, and this person had gone back to the old text by then.
        with(|text| {
            text.value.set("new".into());
            let taken = text.take();
            text.value.set("old".into());
            text.follow("theirs".into());
            assert_eq!(text.ready_as(&taken), None);
            assert_eq!(now(text), ("theirs".into(), false, None));
        });
        // The server's first answer comes after the click.
        Owner::new().with(|| {
            let text = Text::new("");
            text.value.set("new".into());
            let taken = text.take();
            text.follow("old".into());
            assert_eq!(text.ready_as(&taken).as_deref(), Some("new"));
        });
    }

    #[test]
    fn a_field_that_nobody_has_touched_never_empties_what_the_server_has() {
        // Save was pressed before the server's first answer.
        Owner::new().with(|| {
            let text = Text::new("");
            let taken = text.take();
            assert!(taken.is_untouched());
            text.follow("old".into());
            assert_eq!(text.ready_as(&taken).as_deref(), Some("old"));
        });
        // Whoever empties it afterwards wants that.
        with(|text| {
            text.value.set(String::new());
            let taken = text.take();
            assert!(!taken.is_untouched());
            assert_eq!(text.ready_as(&taken).as_deref(), Some(""));
        });
    }

    #[test]
    fn a_long_text_that_comes_late_stands_beside_what_was_typed() {
        Owner::new().with(|| {
            let text = Text::long();
            text.value.set("mine".into());
            let taken = text.take();
            assert!(text.answer(text.ask(), "old".into()));
            assert_eq!(text.ready_as(&taken), None);
            assert_eq!(now(text), ("mine".into(), true, Some("old".into())));
        });
        // There is nothing to read, or nothing was typed.
        for (typed, saved) in [("mine", ""), ("", "old")] {
            Owner::new().with(|| {
                let text = Text::long();
                text.value.set(typed.into());
                text.follow(saved.into());
                assert_eq!(now(text).2, None);
            });
        }
    }

    #[test]
    fn an_answer_from_before_a_save_changes_nothing_on_the_page() {
        Owner::new().with(|| {
            let text = Text::new("");
            let asked = text.ask();
            text.value.set("new".into());
            assert_eq!(text.ready().as_deref(), Some("new"));
            text.saved("new".into());
            assert!(!text.answer(asked, "old".into()));
            assert_eq!(now(text), ("new".into(), false, None));
        });
    }

    #[test]
    fn whoever_has_typed_nothing_sees_what_others_make_of_it() {
        with(|text| {
            text.follow("theirs".into());
            assert_eq!(now(text), ("theirs".into(), false, None));
            text.value.set("mine".into());
            text.follow("others".into());
            let theirs = Some("others".into());
            assert_eq!(now(text), ("mine".into(), true, theirs));
            assert_eq!(text.ready(), None);
        });
    }
}
