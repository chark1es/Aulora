//! Bots and webhooks: programs that write in the workspace, and the tokens with
//! which an AI client works on bots. What may be done and what is shown before a
//! person approves it are in `aulora-client-settings`, for every client.
#![cfg(target_family = "wasm")]
mod approve;
mod bot;
mod code;
mod grants;
mod logs;
mod overview;
mod tokens;
mod variables;
mod webhooks;

use aulora_client_settings::{May, Rights, Why};
use aulora_web_shell::{Place, Route, Shell};
use aulora_web_workspace::{administration, workspace};
use leptos::prelude::*;

/// Draws the webhooks, the list of bots, or the tokens for AI clients.
pub fn page(shell: Shell, place: Place) -> AnyView {
    administration(shell, place, |shell, name, place| match name {
        "webhooks" => webhooks::page(shell, place),
        "bot-tokens" => tokens::page(shell, place),
        _ => overview::page(shell),
    })
}

/// Draws one bot. Its editor, its logs and the comparison before a deployment
/// weigh more than all of the above, so this is a part of its own.
pub fn one(shell: Shell, place: Place) -> AnyView {
    administration(shell, place, |shell, _, place| {
        match place.route.get_untracked() {
            Route::Bot(id) => bot::page(shell, place, id),
            _ => ().into_any(),
        }
    })
}

/// Whether this person may do something now. Tracks their rights.
fn may(ask: impl FnOnce(Rights<'_>) -> May) -> May {
    let workspace = workspace();
    let roles = workspace.roles().get();
    let now = workspace.shell().live().server_time();
    workspace.me().with(|me| {
        me.as_ref().map_or(Err(Why::Unknown), |me| {
            ask(Rights {
                me,
                roles: &roles,
                now,
            })
        })
    })
}

/// When something was last used, for a line of a list.
fn used(at: Option<i64>) -> String {
    let at = at.map(aulora_web_identity::moment);
    at.map_or_else(|| "never used".into(), |at| format!("last used {at}"))
}
