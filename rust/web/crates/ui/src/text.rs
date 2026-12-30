//! What someone types where the server has something too.
use crate::{Show, TextField};
use leptos::prelude::*;
use std::collections::BTreeSet;

/// A text that follows the server until someone types into it. What was typed before the
/// server's first answer stays. If somebody else changes it later, both stand there, and
/// the person chooses.
#[derive(Clone, Copy)]
pub struct Text {
    pub value: RwSignal<String>,
    /// What the server had when they began.
    base: RwSignal<String>,
    theirs: RwSignal<Option<String>>,
    /// What is being saved.
    sent: StoredValue<Option<String>>,
    /// Whether the server has said anything yet.
    known: StoredValue<bool>,
}

/// A text as it was when somebody pressed Save: see [`Text::take`].
#[derive(Clone)]
pub struct Taken {
    pub text: String,
    /// What the server had then. Nothing if it hadn't said that yet.
    base: Option<String>,
    is_untouched: bool,
}

impl Taken {
    /// The field was still waiting for the server, and nobody had typed into it. So they can't
    /// have wanted to save what was in there.
    pub fn is_untouched(&self) -> bool {
        self.is_untouched
    }
}

impl Text {
    /// `now` is there until the server's answer comes.
    pub fn new(now: impl Into<String>) -> Self {
        let now = now.into();
        Self {
            value: RwSignal::new(now.clone()),
            base: RwSignal::new(now),
            theirs: RwSignal::new(None),
            sent: StoredValue::new(None),
            known: StoredValue::new(false),
        }
    }

    /// The server has this now.
    pub fn follow(self, now: String) {
        let Some(base) = self.base.try_get_untracked() else {
            return;
        };
        let typed = self.value.get_untracked();
        let first = !self.known.get_value();
        self.known.set_value(true);
        let own = |sent: &Option<String>| {
            let sent = sent.as_ref();
            sent.is_some_and(|sent| sent.trim() == now.trim())
        };
        let own = self.sent.with_value(own);
        if own && typed != now {
            // They saved this and have gone on, perhaps back to what was there before.
            self.base.set(now);
            self.theirs.set(None);
        } else if typed == base || typed == now {
            self.sent.set_value(None);
            self.base.set(now.clone());
            self.theirs.set(None);
            self.value.set(now);
        } else if first {
            // Whoever is quicker than the answer hasn't lost to anybody.
            self.base.set(now);
        } else if base != now {
            self.theirs.set(Some(now));
        }
    }

    /// The same for a text that is worth reading before it is replaced. If they were quicker than
    /// the server's first answer, both stand there, and they choose.
    pub fn follow_beside(self, now: String) {
        let is_early = self.known.try_get_value() == Some(false);
        self.follow(now.clone());
        let is_other = |typed: &String| typed.trim() != now.trim();
        let is_hidden = is_early && !now.trim().is_empty();
        if is_hidden && self.value.try_with_untracked(is_other) == Some(true) {
            self.theirs.set(Some(now));
        }
    }

    /// Whether the server has said anything yet.
    pub fn is_known(self) -> bool {
        self.known.get_value()
    }

    /// The server takes the blanks around a text away, so they are no change.
    pub fn is_changed(self) -> bool {
        self.value
            .with(|value| self.base.with(|base| value.trim() != base.trim()))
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
        let is_known = self.is_known();
        Taken {
            text: self.value.get_untracked(),
            base: is_known.then(|| self.base.get_untracked()),
            is_untouched: !is_known && !untrack(|| self.is_changed()),
        }
    }

    /// The same as [`Text::ready`] for what was taken before. Nothing, too, if somebody else has
    /// changed it since, also if this person has gone back to the old text meanwhile. If nobody had
    /// typed anything, it is what the server has.
    pub fn ready_as(self, taken: &Taken) -> Option<String> {
        let now = self.base.get_untracked();
        if taken.is_untouched {
            let waits = self.theirs.with_untracked(Option::is_some);
            return (!waits).then_some(now);
        }
        let is_other = |one: &str| one.trim() != now.trim();
        let is_theirs = is_other(&taken.text) && taken.base.as_deref().is_some_and(is_other);
        let waits = is_theirs || self.theirs.with_untracked(Option::is_some);
        let text = (!waits).then(|| taken.text.clone());
        self.sent.set_value(text.clone());
        text
    }

    /// What the server had when they changed it, for a server that compares that.
    pub fn seen(self) -> String {
        self.base.get_untracked()
    }

    /// The same two together, for a command with a field for each. Both are nothing without a
    /// change.
    pub fn sends(self) -> (Option<String>, Option<String>) {
        let change = self.change();
        let seen = change.is_some().then(|| self.seen());
        (change, seen)
    }

    /// The server took this. The page can have heard of it before the answer, and then it isn't
    /// somebody else's.
    pub fn saved(self, text: String) {
        let own = |theirs: &Option<String>| {
            let theirs = theirs.as_ref();
            theirs.is_some_and(|theirs| theirs.trim() == text.trim())
        };
        if self.theirs.try_with_untracked(own) == Some(true) {
            self.theirs.set(None);
        }
        self.sent.try_set_value(None);
        self.base.try_set(text);
        self.known.try_set_value(true);
    }

    /// It is about something else now.
    pub fn reset(self, now: String) {
        self.theirs.try_set(None);
        self.sent.try_set_value(None);
        self.base.try_set(now.clone());
        self.value.try_set(now);
        self.known.try_set_value(true);
    }

    /// Said below a field, with the choice.
    pub fn meanwhile(self) -> AnyView {
        let theirs = self.theirs;
        view! {
            <Show when=move || theirs.with(Option::is_some)>
                <div class="stack">
                    <p class="problem" role="alert">
                        "Somebody else has changed this meanwhile."
                    </p>
                    <pre class="code">{move || theirs.get()}</pre>
                    <div class="actions">
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                if let Some(now) = theirs.get_untracked() {
                                    theirs.set(None);
                                    self.base.set(now);
                                }
                            }
                        >
                            "Keep mine"
                        </button>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                if let Some(now) = theirs.get_untracked() {
                                    theirs.set(None);
                                    self.base.set(now.clone());
                                    self.value.set(now);
                                }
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
        let theirs = text.theirs.get_untracked();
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
            let text = Text::new("");
            text.value.set("mine".into());
            let taken = text.take();
            text.follow_beside("old".into());
            assert_eq!(text.ready_as(&taken), None);
            assert_eq!(now(text), ("mine".into(), true, Some("old".into())));
        });
        // There is nothing to read, or nothing was typed.
        for (typed, saved) in [("mine", ""), ("", "old")] {
            Owner::new().with(|| {
                let text = Text::new("");
                text.value.set(typed.into());
                text.follow_beside(saved.into());
                assert_eq!(now(text).2, None);
            });
        }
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
