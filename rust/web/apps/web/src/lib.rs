//! The signed-in web client: the shell with every feature.
#![cfg(target_family = "wasm")]
use aulora_web_shell::{Options, Route, Shell, View, run};
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// Each package adds its lines, in the order of the rail.
fn features() -> Vec<Box<dyn View>> {
    vec![
        Box::new(aulora_web_chat::Chat),
        Box::new(aulora_web_workspace::People),
        Box::new(aulora_web_workspace::Invitation),
        Box::new(aulora_web_identity::Preferences),
        Box::new(aulora_web_identity::Recovery),
        Box::new(aulora_web_workspace::Admin),
    ]
}

/// Each part finds the ones before it.
fn begin(shell: Shell) {
    aulora_web_identity::begin(shell);
    aulora_web_workspace::begin(shell);
    aulora_web_chat::begin(shell);
}

fn above(shell: Shell) -> AnyView {
    view! { {aulora_web_identity::above(shell)} {aulora_web_workspace::above(shell)} }.into_any()
}

#[wasm_bindgen(start)]
pub fn start() {
    // Before anything else reads the address: it can hold a secret.
    aulora_web_identity::arrive();
    run(Options {
        begin,
        above,
        start: Some(Route::Chat),
        ..Options::new(features(), aulora_web_identity::sign_in)
    });
}
