//! The present call at the end of the rail: the way to it, and what one needs most. Narrow
//! pages have no rail, so there the bar has these buttons.
use crate::{
    desk::{Desk, desk},
    text,
};
use aulora_client_calls::Session;
use aulora_web_shell::Route;
use aulora_web_ui::{Show, icon, icons};
use leptos::prelude::*;

/// Draws no element without a call, so that its place is hidden.
pub fn rail() -> AnyView {
    let desk = desk();
    let here = move || desk.read(|session| session.link().is_some()) == Some(true);
    view! { <Show when=here>{controls(desk)}</Show> }.into_any()
}

fn controls(desk: Desk) -> AnyView {
    let is = move |what: fn(&Session) -> bool| desk.read(what) == Some(true);
    let quiet = move || is(|session| session.media().muted || session.media().deafened);
    let deaf = move || is(|session| session.media().deafened);
    let speaks = move || is(|session| session.rights().speak && !session.is_silenced());
    let call = move || {
        desk.read(|session| session.call().map(|call| call.id.clone()))
            .flatten()
    };
    let address = move || call().map(|id| Route::Call(id).to_string());
    view! {
        <section class="rail-call" aria-label="Call controls">
            <a href=address aria-label="Open the call" data-tip="Open the call">
                {icon(icons::WAVE)}
                <span class="rail-time" aria-hidden="true">
                    {move || text::lasts(desk)}
                </span>
            </a>
            <Show when=speaks>
                <button
                    class="icon-button"
                    type="button"
                    data-call="mute"
                    aria-label="Mute"
                    data-tip=move || if quiet() { "Unmute" } else { "Mute" }
                    aria-pressed=move || quiet().to_string()
                    on:click=move |_| desk.mute(!quiet())
                >
                    {move || icon(if quiet() { icons::MIC_OFF } else { icons::MIC })}
                </button>
            </Show>
            <button
                class="icon-button"
                type="button"
                aria-label="Deafen"
                data-tip=move || if deaf() { "Hear the others again" } else { "Deafen" }
                aria-pressed=move || deaf().to_string()
                on:click=move |_| desk.deafen(!deaf())
            >
                {icon(icons::HEADPHONES)}
            </button>
            <button
                class="icon-button"
                type="button"
                aria-label="Hang up"
                data-tip="Hang up"
                on:click=move |_| desk.act(|session, _| session.leave())
            >
                {icon(icons::HANGUP)}
            </button>
        </section>
    }
    .into_any()
}
