//! A client of small features over the fake server, for the shell's browser
//! tests. It also shows how a feature is written. It is never part of a
//! release, and its `demo` command and query aren't product types.
#![cfg(target_family = "wasm")]
mod calls;
mod room;
mod sign_in;

use aulora_api::{Config, Id};
use aulora_web_shell::{Badge, Feature, Options, Place, Route, Shell, ThemePicker, View, run};
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn start() {
    let features: Vec<Box<dyn View>> = vec![
        Box::new(room::Room),
        Box::new(Pads),
        Box::new(SwitchedOff),
        Box::new(aulora_web_calls::Calls {
            stage: calls::STAGE,
            moderate: calls::MODERATE,
        }),
    ];
    run(Options {
        begin: calls::begin,
        above: calls::above,
        rail_end: calls::rail_end,
        home_end: |_| view! { <ThemePicker /> }.into_any(),
        ..Options::new(features, sign_in::sign_in)
    });
}

/// Views with text of their own, to test what a visit elsewhere keeps.
struct Pads;

impl Feature for Pads {
    fn name(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Notes")
    }
    fn home(&self) -> Route {
        Route::Notes
    }
}

impl View for Pads {
    fn badge(&self, _: Shell) -> Signal<Badge> {
        Signal::derive(|| Badge {
            for_you: 0,
            activity: true,
        })
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let Route::Note(id) = place.route.get_untracked() else {
            return view! {
                <div class="page">
                    <h1>"Notes"</h1>
                    <ul role="list" class="links">
                        {(1..=6)
                            .map(|n| {
                                view! {
                                    <li>
                                        <a href=format!("/notes/n{n}")>{format!("Pad {n}")}</a>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                    // The real client has this below a channel.
                    {Id::new("porch").map(aulora_web_calls::occupants)}
                </div>
            }
            .into_any();
        };
        let text = RwSignal::new(String::new());
        shell.protect(Signal::derive(move || text.with(|t| !t.is_empty())));
        view! {
            <div class="page">
                <h1>{format!("Pad {id}")}</h1>
                <textarea
                    aria-label="Text"
                    autocomplete="off"
                    prop:value=move || text.get()
                    on:input=move |event| text.set(event_target_value(&event))
                ></textarea>
                <button class="button" type="button" on:click=move |_| text.set(String::new())>
                    "Discard"
                </button>
            </div>
        }
        .into_any()
    }
}

/// The fake server doesn't offer this.
struct SwitchedOff;

impl Feature for SwitchedOff {
    fn name(&self) -> &'static str {
        "calendar"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Calendar")
    }
    fn home(&self) -> Route {
        Route::Calendar
    }
    fn available(&self, config: &Config) -> bool {
        config.capabilities.iter().any(|c| c == "calendar")
    }
}

impl View for SwitchedOff {
    fn view(&self, _: Shell, _: Place) -> AnyView {
        ().into_any()
    }
}
