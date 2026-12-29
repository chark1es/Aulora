//! Somebody calls. It is said once, and the focus stays where it is. The notices play the sound,
//! by what this person chose.
use crate::desk::Desk;
use aulora_api::{Id, calls::Call};
use aulora_client_calls::{Target, devices::Switch};
use aulora_web_ui::{For, Show};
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
    view! {
        <div role="alert">
            <For each=move || calls.get() key=|call| call.clone() let((id, text))>
                {
                    let (answered, unseen, declined) = (id.clone(), id.clone(), id);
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
                            // Whoever hasn't chosen to join with it is unseen anyway.
                            <Show when=move || desk.has(Switch::JoinWithCamera)>
                                {
                                    let unseen = unseen.clone();
                                    view! {
                                        <button
                                            class="button"
                                            type="button"
                                            on:click=move |_| {
                                                desk.join_unseen(Target::Call(unseen.clone()));
                                            }
                                        >
                                            "Answer without camera"
                                        </button>
                                    }
                                }
                            </Show>
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| {
                                    let call = declined.clone();
                                    (desk.facts.declined)(&call);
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
