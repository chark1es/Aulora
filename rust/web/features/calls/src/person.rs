//! What can be done about one person in a call: the button for it. What it opens is in
//! `moderate`.
use crate::{desk::Desk, text};
use aulora_api::{Id, calls::Participant};
use aulora_web_ui::Show;
use leptos::prelude::*;

/// What the page of a call asks to be done. A copy refers to the same page.
#[derive(Clone, Copy)]
pub struct Manage {
    pub call: StoredValue<Id>,
    /// Whom something is to be done about.
    pub who: RwSignal<Option<Id>>,
    /// Whether the call is to end for everyone.
    pub ending: RwSignal<bool>,
}

impl Manage {
    pub fn new(call: StoredValue<Id>) -> Self {
        Self {
            call,
            who: RwSignal::new(None),
            ending: RwSignal::new(false),
        }
    }

    /// Whether there is anything to show for it. Tracks it.
    pub fn is_asked(self, desk: Desk) -> bool {
        let out = || self.call.with_value(|call| !desk.put_out(call).is_empty());
        self.who.with(Option::is_some) || self.ending.get() || out()
    }

    /// Opens it for somebody, if there is anything to be done about them.
    pub fn button(
        self,
        desk: Desk,
        row: impl Fn() -> Option<Participant> + Copy + Send + Sync + 'static,
    ) -> AnyView {
        let user = Memo::new(move |_| row().map(|row| row.user));
        let offered = move || {
            user.with(|user| {
                let user = user.as_ref()?;
                Some(
                    !self
                        .call
                        .with_value(|call| desk.offers(call, user))
                        .is_empty(),
                )
            }) == Some(true)
        };
        let label = move || {
            let name = row().map(|row| text::name(desk, &row.user, row.guest.as_ref()));
            format!("Manage {}", name.unwrap_or_default())
        };
        view! {
            <Show when=offered>
                <button
                    class="button"
                    type="button"
                    aria-haspopup="dialog"
                    aria-label=label
                    on:click=move |_| self.who.set(user.get_untracked())
                >
                    "Manage"
                </button>
            </Show>
        }
        .into_any()
    }
}
