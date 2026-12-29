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
    /// Whether the server has said anything yet.
    known: StoredValue<bool>,
    /// What went to the server last. A stream can bring it back before the answer comes.
    sent: StoredValue<Option<String>>,
}

impl Text {
    /// `now` is there until the server's answer comes.
    pub fn new(now: impl Into<String>) -> Self {
        let now = now.into();
        Self {
            value: RwSignal::new(now.clone()),
            base: RwSignal::new(now),
            theirs: RwSignal::new(None),
            known: StoredValue::new(false),
            sent: StoredValue::new(None),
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
        if typed != now && self.sent.with_value(|sent| sent.as_ref() == Some(&now)) {
            // Their own. What they have typed since is a change, also if it is the text from before.
            self.sent.set_value(None);
            self.base.set(now);
            self.theirs.set(None);
        } else if typed == base || typed == now {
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
        let ready = (!waits).then(|| self.value.get_untracked());
        self.sent.set_value(ready.clone());
        ready
    }

    /// The server took this. The page can have heard of it before the answer, and then it isn't
    /// somebody else's.
    pub fn saved(self, text: String) {
        let own = |theirs: &Option<String>| theirs.as_ref() == Some(&text);
        if self.theirs.try_with_untracked(own) == Some(true) {
            self.theirs.set(None);
        }
        self.base.try_set(text);
        self.sent.try_set_value(None);
        self.known.try_set_value(true);
    }

    /// It is about something else now.
    pub fn reset(self, now: String) {
        self.theirs.try_set(None);
        self.base.try_set(now.clone());
        self.value.try_set(now);
        self.sent.try_set_value(None);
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
