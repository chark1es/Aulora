//! What can be done about one person in a call. One dialog serves the whole page.
use crate::{
    desk::{Desk, on_change},
    text,
};
use aulora_api::{Id, calls::Participant};
use aulora_client_calls::moderate::removal;
use aulora_web_ui::{Confirm, Dialog, For, Show};
use leptos::prelude::*;

/// The dialog of a page. A copy refers to the same one.
#[derive(Clone, Copy)]
pub struct Manage {
    call: StoredValue<Id>,
    who: RwSignal<Option<Id>>,
}

impl Manage {
    pub fn new(call: StoredValue<Id>) -> Self {
        Self {
            call,
            who: RwSignal::new(None),
        }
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

    pub fn dialog(self, desk: Desk) -> AnyView {
        let Self { call, who } = self;
        let (open, sure) = (RwSignal::new(false), RwSignal::new(false));
        on_change(move || open.set(who.with(Option::is_some)));
        on_change(move || {
            // Closed by Escape or its own button.
            if !open.get() && who.with_untracked(Option::is_some) {
                who.set(None);
            }
        });
        let row = Memo::new(move |_| {
            who.with(|who| call.with_value(|call| desk.row(call, who.as_ref()?)))
        });
        // It stays while the dialog closes, and for the question after it.
        let name = Memo::new(move |before: Option<&String>| {
            let name = row.with(|row| {
                let row = row.as_ref()?;
                Some(text::name(desk, &row.user, row.guest.as_ref()))
            });
            name.or_else(|| before.cloned()).unwrap_or_default()
        });
        let offers = Memo::new(move |_| {
            who.with(|who| {
                let who = who.as_ref()?;
                Some(call.with_value(|call| desk.offers(call, who)))
            })
            .unwrap_or_default()
        });
        // One button for both, so that it keeps the focus.
        let silence = move || {
            let silences = offers.get_untracked().silence;
            if let Some((user, silences)) = who.get_untracked().zip(silences) {
                desk.silence(call.get_value(), user, silences);
            }
        };
        let gives_back = move || offers.get().silence == Some(false);
        let leaving = StoredValue::new(None::<Id>);
        let words = move || row.with(|row| row.as_ref().map(|row| text::state(desk, row)));
        view! {
            <Dialog open title=name>
                <p class="hint">
                    {move || words().unwrap_or_else(|| "They aren't in the call any more.".into())}
                </p>
                <div class="stack">
                    <Show when=move || offers.get().silence.is_some()>
                        <button class="button" type="button" on:click=move |_| silence()>
                            {move || {
                                if gives_back() {
                                    "Give the microphone back"
                                } else {
                                    "Take the microphone away"
                                }
                            }}
                        </button>
                        <p class="hint">
                            {move || {
                                if gives_back() {
                                    "They stay muted until they unmute themselves."
                                } else {
                                    "Nobody hears them until a moderator gives it back."
                                }
                            }}
                        </p>
                    </Show>
                    <Show when=move || offers.get().remove>
                        <button
                            class="button danger"
                            type="button"
                            on:click=move |_| {
                                leaving.set_value(who.get_untracked());
                                who.set(None);
                                sure.set(true);
                            }
                        >
                            "Remove from the call…"
                        </button>
                    </Show>
                </div>
            </Dialog>
            <Confirm
                open=sure
                title=Signal::derive(move || format!("Remove {}?", name.get()))
                text=Signal::derive(move || name.with(|name| removal(name)))
                action="Remove"
                on_yes=Callback::new(move |()| {
                    if let Some(user) = leaving.get_value() {
                        desk.remove(call.get_value(), user, true);
                    }
                })
            />
        }
        .into_any()
    }

    /// Whoever was put out from here, with the way back.
    pub fn put_out(self, desk: Desk) -> AnyView {
        let call = self.call;
        let out = move || call.with_value(|call| desk.put_out(call));
        view! {
            <For each=out key=Clone::clone let(user)>
                {
                    let named = user.clone();
                    let user = StoredValue::new(user);
                    view! {
                        <p class="notice">
                            {move || format!("You removed {}. ", (desk.facts.person)(&named))}
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| {
                                    desk.remove(call.get_value(), user.get_value(), false);
                                }
                            >
                                "Let them in again"
                            </button>
                        </p>
                    }
                }
            </For>
        }
        .into_any()
    }
}
