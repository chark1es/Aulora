//! What someone types where the server has something too.
use crate::{Show, TextField};
use leptos::prelude::*;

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
        let own = self.sent.with_value(|sent| sent.as_ref() == Some(&now));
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

    pub fn is_changed(self) -> bool {
        self.value
            .with(|value| self.base.with(|base| value != base))
    }

    /// What to save, or nothing while somebody else's text waits for a choice.
    pub fn ready(self) -> Option<String> {
        let waits = self.theirs.with_untracked(Option::is_some);
        let text = (!waits).then(|| self.value.get_untracked());
        self.sent.set_value(text.clone());
        text
    }

    /// The server took this. The page can have heard of it before the answer, and then it isn't
    /// somebody else's.
    pub fn saved(self, text: String) {
        let own = |theirs: &Option<String>| theirs.as_ref() == Some(&text);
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

#[cfg(test)]
mod tests {
    use super::*;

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
