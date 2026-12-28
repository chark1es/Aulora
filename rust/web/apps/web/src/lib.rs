//! The signed-in web client: the shell with every feature.
#![cfg(target_family = "wasm")]
mod parts;

use aulora_web_shell::{Later, Options, Route, Shell, View, later, run};
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// Each package adds its lines, in the order of the rail.
fn features() -> Vec<Box<dyn View>> {
    vec![
        Box::new(aulora_web_chat::Chat),
        Box::new(Later(parts::BOARDS, parts::BOARD)),
        Box::new(Later(parts::LIBRARY, parts::NOTES)),
        Box::new(Later(parts::SHELVES, parts::FILES)),
        Box::new(Later(aulora_web_workspace::People, parts::PEOPLE)),
        Box::new(Later(aulora_web_workspace::Invitation, parts::INVITATION)),
        Box::new(Later(
            aulora_web_identity::Preferences::OUTLINE,
            parts::PREFERENCES,
        )),
        Box::new(Later(aulora_web_identity::Recovery, parts::RECOVERY)),
        Box::new(Later(parts::ADMINISTRATION, parts::ADMIN)),
    ]
}

/// Each part finds the ones before it.
fn begin(shell: Shell) {
    aulora_web_identity::begin(shell, parts::VISIT);
    aulora_web_workspace::begin(shell);
    aulora_web_attachments::begin(shell, parts::ATTACHMENTS);
    aulora_web_chat::begin(shell);
}

fn sign_in(shell: Shell) -> AnyView {
    later(shell, "Sign in to Aulora", parts::SIGN_IN, None)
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
        // The last one first. What few people ever open comes when they do: the
        // pages about the server, and those about bots.
        parts: vec![
            parts::ADMIN,
            parts::SIGN_IN,
            parts::PREFERENCES,
            parts::PEOPLE,
            parts::BOARD_SETTINGS,
            parts::CARD,
            parts::FILE,
            parts::FILES,
            parts::NOTE,
            parts::NOTES,
            parts::BOARD,
            parts::TRAY,
            parts::ATTACHED,
        ],
        ..Options::new(features(), sign_in)
    });
}
