//! Somebody calls. It is said once, and the focus stays where it is.
use crate::{
    desk::{Desk, on_change},
    tone::Tone,
};
use aulora_api::{Id, calls::Call};
use aulora_client_calls::Target;
use aulora_web_ui::For;
use leptos::prelude::*;

fn sentence(desk: Desk, call: &Call) -> String {
    let caller = (desk.facts.person)(&call.initiator);
    let direct = call.channel.as_ref().and_then(desk.facts.channel);
    match direct {
        // In a conversation of two, its name is the caller's.
        Some(place) if place.title != caller => format!("{caller} is calling in {}.", place.title),
        _ => format!("{caller} is calling."),
    }
}

pub fn incoming(desk: Desk) -> AnyView {
    let calls = Memo::new(move |_| {
        let now = desk.clock.get();
        desk.read(|session| session.incoming(now).cloned().collect::<Vec<Call>>())
            .unwrap_or_default()
            .iter()
            .map(|call| (call.id.clone(), sentence(desk, call)))
            .collect::<Vec<(Id, String)>>()
    });
    let rings = Memo::new(move |_| calls.with(|calls| !calls.is_empty()));
    let tone = StoredValue::new_local(None::<Tone>);
    on_change(move || {
        // Dropping it is silence.
        tone.set_value(rings.get().then(Tone::ring));
    });
    view! {
        <div role="alert">
            <For each=move || calls.get() key=|call| call.clone() let((id, text))>
                {
                    let (answered, declined) = (id.clone(), id);
                    view! {
                        <section class="ringing" aria-label="Incoming call">
                            <p>{text}</p>
                            <button
                                class="button primary"
                                type="button"
                                on:click=move |_| desk.join(Target::Call(answered.clone()))
                            >
                                "Answer"
                            </button>
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| {
                                    let call = declined.clone();
                                    desk.act(move |session, _| session.decline(&call));
                                }
                            >
                                "Decline"
                            </button>
                        </section>
                    }
                }
            </For>
        </div>
    }
    .into_any()
}
