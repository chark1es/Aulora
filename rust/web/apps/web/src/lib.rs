//! The signed-in web client: the shell with every feature.
#![cfg(target_family = "wasm")]
use aulora_web_shell::{Options, Shell, View, run};
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// Each package adds one line, in the order of the rail:
/// `Box::new(aulora_web_chat::Chat),`
fn features() -> Vec<Box<dyn View>> {
    vec![]
}

/// The identity package replaces this.
fn sign_in(_: Shell) -> AnyView {
    view! {
        <main class="starting">
            <h1>"Sign in to Aulora"</h1>
            <p>"This version of Aulora on the web can't sign in yet."</p>
        </main>
    }
    .into_any()
}

#[wasm_bindgen(start)]
pub fn start() {
    run(Options {
        features: features(),
        sign_in,
    });
}
