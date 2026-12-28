//! The signed-in web client: the shell with every feature.
#![cfg(target_family = "wasm")]
mod parts;

use aulora_api::access::ChannelKind;
use aulora_web_calls::{Facts, Room};
use aulora_web_shell::{Later, Options, Route, Shell, View, later, run};
use aulora_web_workspace::workspace;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// Each package adds its lines, in the order of the rail.
fn features() -> Vec<Box<dyn View>> {
    vec![
        Box::new(parts::WAITING),
        Box::new(aulora_web_chat::Chat),
        Box::new(Later(parts::CALL_PAGE, parts::CALL)),
        Box::new(parts::BOARDS),
        Box::new(Later(parts::LIBRARY, parts::NOTES)),
        Box::new(Later(parts::SHELVES, parts::FILES)),
        Box::new(Later(aulora_web_workspace::People, parts::PEOPLE)),
        Box::new(Later(aulora_web_workspace::Invitation, parts::INVITATION)),
        Box::new(Later(parts::SETTINGS, parts::PREFERENCES)),
        Box::new(Later(aulora_web_identity::Recovery, parts::RECOVERY)),
        Box::new(parts::ADMINISTRATION),
    ]
}

/// Each part finds the ones before it.
fn begin(shell: Shell) {
    aulora_web_identity::begin(shell, parts::VISIT);
    aulora_web_workspace::begin(shell, parts::DIALOGS, parts::JOIN, parts::EMOJIS);
    aulora_web_attachments::begin(shell, parts::ATTACHMENTS);
    aulora_web_notices::begin(shell, parts::NOTICES);
    aulora_web_chat::begin(shell, parts::CHAT);
    aulora_web_calls::begin(shell, facts(), parts::CALL_ENGINE);
}

/// What calls need to know of the workspace.
fn facts() -> Facts {
    Facts {
        person: |id| workspace().name(id),
        channel: |id| {
            let channel = workspace().channel(id)?;
            Some(Room {
                title: workspace().title(&channel),
                voice: channel.kind == ChannelKind::Voice,
                direct: channel.kind.is_direct(),
            })
        },
        switched_on: || {
            let about = workspace().about();
            about.with(|about| about.as_ref().map(|about| about.voice_enabled))
        },
        owner: || workspace().is_owner(),
        silence: aulora_web_notices::silence,
        declined: aulora_web_notices::declined,
    }
}

fn sign_in(shell: Shell) -> AnyView {
    later(shell, "Sign in to Aulora", parts::SIGN_IN, None)
}

fn above(shell: Shell) -> AnyView {
    view! {
        {aulora_web_identity::above(shell)}
        {aulora_web_workspace::above(shell)}
        {aulora_web_notices::above(shell)}
        {aulora_web_chat::above(shell)}
        {aulora_web_calls::above(shell, parts::CALLS)}
    }
    .into_any()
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
            parts::HERE,
            parts::EMOJI,
            parts::JUMP,
            parts::PEOPLE,
            parts::BOARD_SETTINGS,
            parts::BOARD_LIST,
            parts::BOARD_TOOLS,
            parts::CARD,
            parts::FILE,
            parts::FILES,
            parts::NOTE,
            parts::NOTES,
            parts::BOARD,
            parts::FOR_YOU,
            parts::TRAY,
            parts::ATTACHED,
            parts::DIALOGS,
            parts::THREADS,
        ],
        ..Options::new(features(), sign_in)
    });
}
